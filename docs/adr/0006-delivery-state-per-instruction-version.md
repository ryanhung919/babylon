---
status: accepted
---
# Delivery state is per agent and per instruction version

The resolver tracks delivery per agent, in units of instruction versions, not whole chains or worktrees. Dragunov alone has about 80 worktrees whose instruction files are usually identical, and re-sending a whole chain whenever a deeper directory is touched, or one file is edited, wastes context.

## Agent identity

The key is `(provider, session_id, agent_id)`, with `main` when `agent_id` is absent. The provider namespace keeps Babylon agent-agnostic. Repository, worktree and path are never part of agent identity. Subagents keep independent delivery state and context epochs, and inherit nothing from the parent.

## Instruction version

A version is identified by repository identity (canonical git common directory), repository-relative path and content hash. The hash covers the file's resolved native imports, because an unchanged parent file does not imply unchanged imported content. The resolver keeps every delivered version, not only the latest per path: two worktrees may hold different versions of one file, both may be in context, and switching back to a delivered version resends nothing.

Delivered versions are distinct from the versions that apply to the current operation. A first touch emits only versions not yet delivered, plus a concise ordered **chain header** naming the applicable versions and their precedence. The header is emitted only when applicability would otherwise be ambiguous; an identical chain in another worktree produces no output. Header and newly emitted content follow ADR 0002: emitted, then delivered at a model-response boundary, and an operation that needs scope information may not proceed before it.

## Chain changes

Added, modified, deleted and overridden files, changes in precedence and changed imports all change the applicable set. A delivered version that was deleted or superseded may still be in context, so the resolver emits a supersession notice saying it no longer applies. It does not silently drop the version from state.

## State storage

- One small JSON file per agent under a state directory outside git. No database and no daemon.
- A separate, stable advisory lock file serialises transitions. The JSON file is replaced by atomic rename and is never itself the lock target.
- Transitions are atomic and safe under concurrent hooks. An ordinary no-op hook execution does not rewrite unchanged state.
- Identifiers used in filesystem paths are validated before use. Malformed or corrupted state is treated conservatively: it is discarded, chains are re-delivered, and the file is replaced.
- Cleanup stays out of the hot hook path and needs nobody to run it (ADR 0016). The session-end hook removes that session's state, and the session-start hook prunes a bounded number of stale files. Each removal takes the file's lock, and state belonging to an active session is never removed.

### As built

- The state of an agent is `~/.local/state/babylon/agents/sessions/<provider>/<session id>/main.json`, or `agent-<agent id>.json` for a subagent, so a subagent whose id is `main` is not the main agent.
- A session's agents share one lock, one of 64 fixed files under `agents/locks/`, chosen by the session's id. Hooks never delete a lock file: two holders could then each lock a file of their own.
- An event that begins an epoch first removes the agent's state, then works out what the new epoch holds. A hook killed in between leaves no credit from the epoch before.
- State is written without waiting for the disk. After a power cut it may be old or damaged. No agent outlives one, and a resumed session begins a new epoch.
- **An active session** is one with a hook run in the last 30 days. A hook that finds its agent's state file a day old brings its modification time up to date, without rewriting it. A session start looks at up to 64 sessions and removes those not seen for 30 days.

## Resume and fork

State is preserved across a resume only where native identity and context retention are verified.

- **Claude 2.1.332, verified:** `--resume` keeps the same `session_id` (`SessionStart` source `resume`) and the model still holds earlier hook-injected context. State is preserved. Interactive `/resume` follows the same session model but is an acceptance test.
- **Claude fork, verified:** `--fork-session` produces a new `session_id` (source `fork`) while retaining the parent's context, and the payload carries no parent identifier. Babylon cannot link the two, so a fork starts with empty state and chains are re-delivered lazily. Some duplication in context is accepted over trusting unlinkable state.
- **Anything unverified**, including Codex, invalidates state and re-delivers lazily. A familiar session id alone is not evidence.

## Performance and limits

The cost of instruction discovery, content hashing, lock acquisition and JSON processing is benchmarked against the p95 hook target before any cache or invalidation machinery is added. Per-file delivery reduces redundant context but does not guarantee that a large file or chain fits a provider's cap; the over-limit handling of ADR 0002 stays and instructions are never silently truncated.
