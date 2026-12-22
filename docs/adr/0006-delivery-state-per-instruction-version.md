---
status: accepted, amended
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

- One small JSON file per agent under a state directory outside git, and beside it one epoch mark. No database and no daemon.
- Separate, stable advisory lock files serialise transitions, except the start of an epoch, which must take effect even when a lock cannot be had. The JSON file is replaced by atomic rename and is never itself the lock target.
- Transitions are atomic and safe under concurrent hooks. An ordinary no-op hook execution does not rewrite unchanged state.
- Identifiers used in filesystem paths are validated before use. Malformed or corrupted state is treated conservatively: it is discarded, chains are re-delivered, and the file is replaced.
- Cleanup stays out of the hot hook path and needs nobody to run it (ADR 0016). The session-end hook removes that session's state, and the session-start hook prunes a bounded number of stale files. Each removal takes the session's lock, and state belonging to an active session is never removed.

### As built

- The state of an agent is `~/.local/state/babylon/agents/sessions/<provider>/<session id>/main.json`, or `agent-<agent id>.json` for a subagent, so a subagent whose id is `main` is not the main agent.
- **Epoch mark.** `main.epoch`, or `agent-<agent id>.epoch`, names the epoch the agent is in by a number and a random nonce. The state names the epoch it was written in, and is trusted only while the mark names the same one. An event that begins an epoch overwrites the mark first, without a lock. From the instant the old mark is emptied, no earlier credit counts: not when the start never gets a lock, not when it is killed before it writes the new state, and not when a hook that had read the old state writes it back afterwards. The mark is written in place, not replaced by a rename: a mark cut short names no epoch, which is what is wanted, and it leaves nothing to clean up.
- **Every session start leaves a mark**, also outside every project, where Babylon otherwise does nothing: a hook of the epoch before may still be running. It goes when the session ends or is stale.
- **A mark that cannot be written** cannot end an epoch. The start then says in its notice that it could not be recorded, as it does when the new state cannot be written. A reader opens the mark for writing too, and trusts no state when it cannot. What stays open is a mark that could not be written at the start and can be at a later hook.
- **What the gate (#28) must do.** An agent without trusted state holds nothing, whatever the reason: the gate delivers, and never takes credit from the state another way. It records a delivery only while the mark still names the epoch it decided in, so a delivery decided before a clear is not credited after it.
- **Locks.** A change of an agent's state holds two: the agent's, exclusively, and its session's, shared. Removing a session holds the session's exclusively. A session's agents often run hooks at once and never wait for each other. Each is one of 64 fixed files of its kind under `agents/locks/`, chosen by the id. Hooks never delete a lock file: two holders could then each lock a file of their own.
- State is written without waiting for the disk. After a power cut it may be old or damaged. No agent outlives one, and a resumed session begins a new epoch.
- **An active session** is one with a hook run in the last 30 days. The modification time of the session's folder says when. Any hook that names the session, of any of its agents and wherever it runs, brings it up to date when it is a day old, and writes nothing else for it. A session start inside a project looks at up to 64 sessions and removes those not seen for 30 days.

## Resume and fork

State is preserved across a resume only where native identity and context retention are verified.

- **Claude 2.1.332, verified:** `--resume` keeps the same `session_id` (`SessionStart` source `resume`) and the model still holds earlier hook-injected context. State is preserved. Interactive `/resume` follows the same session model but is an acceptance test.
- **Claude fork, verified:** `--fork-session` produces a new `session_id` (source `fork`) while retaining the parent's context, and the payload carries no parent identifier. Babylon cannot link the two, so a fork starts with empty state and chains are re-delivered lazily. Some duplication in context is accepted over trusting unlinkable state.
- **Anything unverified**, including Codex, invalidates state and re-delivers lazily. A familiar session id alone is not evidence.
- **As built,** every resume begins a new epoch with empty state, on Claude Code too (#32, closed as not needed). The chains come once more, at the next first touch.

## Performance and limits

The cost of instruction discovery, content hashing, lock acquisition and JSON processing is benchmarked against the p95 hook target before any cache or invalidation machinery is added. Per-file delivery reduces redundant context but does not guarantee that a large file or chain fits a provider's cap; the over-limit handling of ADR 0002 stays and instructions are never silently truncated.

## Amended: the smallest complete resolver (#31)

No chain header and no supersession notice are built. The text of each delivery says that a file in it replaces any earlier text of the same file in that worktree, and that where two files disagree the one for the more specific folder counts. So a changed file is delivered alone, and still takes its place.

The accepted limit: an agent is not told when a file it holds was deleted, or was put back to a version it already holds. It learns that at its next context epoch.
