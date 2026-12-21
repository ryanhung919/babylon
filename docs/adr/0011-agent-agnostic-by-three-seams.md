---
status: accepted, amended by ADR 0020, ADR 0021 and ADR 0022
---
# The core is agent-agnostic through three seams; only the Claude adapter is built

Babylon keeps its resolver, policy and provisioning logic free of provider branching, but builds exactly one adapter, for Claude Code. Codex is used only occasionally, so a second adapter would be paid for in fixtures, a second discovery dialect and a second install path without a regular consumer. Agnosticism is therefore limited to three seams that cost almost nothing to keep:

- **Agent identity** is namespaced by provider: `(provider, session_id, agent_id)` (ADR 0006).
- **Discovery dialect** is one function per provider, from a target to an ordered list of instruction versions (ADR 0007).
- **Adapter** translates a provider's native hook payloads and responses to Babylon's own event and decision types.

Nothing else is generalised ahead of a second provider: no trait hierarchies, no Codex dialect, fixtures or install path.

## Consequences

- Codex findings recorded in earlier ADRs stay as research for a future adapter. They are not requirements.
- `babylon install` modifies Claude configuration only (ADR 0008). Existing Codex files and wiring are neither changed nor depended on.
- Acquisition by command stays deferred until a provider needs it (ADR 0004).
- A second adapter is added when Codex use becomes regular, and it must satisfy the delivery invariant of ADR 0002 before it is trusted.

## Amended by ADR 0020

The statusline has a Codex adapter and a Codex install path. Hooks are unchanged: only the Claude adapter is built for them.

## Amended by ADR 0021

Codex use became regular, so the second adapter is built: hooks, registration, health and verification reach each provider through one `Provider` boundary. The three seams stand. "Only the Claude adapter is built" and the consequences that leave Codex alone no longer hold for the foundation; delivery on Codex still waits for ADR 0002's invariant.

## Amended by ADR 0022

The three seams stand, and two of them are now data. The discovery dialect is a description that one engine reads, and an adapter also declares its capabilities, which the core reads in place of ever learning which provider an event came from.
