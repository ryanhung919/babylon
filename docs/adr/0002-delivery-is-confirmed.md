---
status: accepted, amended by ADR 0022
---
# Instruction delivery is confirmed at a model-response boundary, never assumed

A chain is `emitted` when the hook produces it and `delivered` only when a later event proves the agent made a model request that included it and received a response. Compliance is never tracked. Marking at emission would claim success for output that was truncated, spilled to disk, or attached to a call that never reached the model.

The governing invariant: **no operation generated in the same model response that triggered an emission may rely on the newly emitted instructions.** The model issued every call in a response before it saw any result, so siblings are refused rather than trusted.

## Promotion

- **Claude (verified on 2.1.332).** In one parallel batch the log showed `PreToolUse` (A), `PreToolUse` (B), `PostToolUse` (A, B), then `PreToolUse` for a third sibling, then `PostToolBatch`. A sibling's `PreToolUse` can follow earlier siblings' `PostToolUse`, so neither "the next event" nor "all in-flight calls finished" proves a new response. The boundary is `PostToolBatch`. After it, only an event attributable to a subsequent model response promotes: a `PreToolUse` (a tool call that response generated) or a `Stop` (its final message). `PostToolBatch`, `SessionStart`, `UserPromptSubmit` and compaction events do not promote. A batch whose only call is refused still fires `PostToolBatch`, with no `PostToolUse`, and the retry's `PreToolUse` follows it, so a refusal cannot strand a chain in `emitted`.
- **Other providers.** Only the Claude adapter is built. No batch-boundary event was found in Codex's docs or source, so no promotion rule exists for it; a future adapter's rule must be validated against the invariant above.

## Consequences

- While a chain is emitted but unconfirmed, any operation that needs it (a file write or an acquisition) is refused or reported pending, never passed; every other call is allowed silently with no re-injection.
- Nothing is ever emitted truncated. A chain larger than the agent's cap (10,000 characters on Claude) is delivered one instruction version at a time across successive refusals, each under the cap. If a single file exceeds the cap, reads stay allowed and every other operation in that repository is refused with a message to shorten or split the file; `babylon doctor` warns before a file reaches the cap. The largest chain today is about 3,400 characters.
- State is per agent. Codex subagent hooks share the parent's `session_id`, so state keys on agent identity too. Verified on Claude 2.1.332: main-agent events carry no `agent_id`, and a subagent's `PreToolUse`, `PostToolUse` and `PostToolBatch` carry its `agent_id` and `agent_type`, so a subagent's boundary is its own. `PostToolBatch` also lists the batch's `tool_calls` with their `tool_use_id`s, so batch membership is exact rather than inferred.
- Every transition validates the context epoch and the instruction hash, and is safe under concurrent hooks from one agent.
- Claude is the only adapter built. Codex was researched so the core stays agent-agnostic. Its hook adapter exists for the foundation (ADR 0021); it delivers nothing until a promotion rule for it satisfies the invariant.

## Amended by ADR 0022

Codex now has a promotion rule that satisfies the invariant. It has no batch event, but it builds the next model request only after every output of the previous response is recorded. So the agent's next `PreModelRequest` with `kind: "sampling"` is its boundary, and after it the next `PreToolUse` or `Stop` from that agent promotes. A compaction request is not a boundary. A retried request (same `request_id`) is a boundary again: before the retry Codex drains its running tools into history, and the retry sends their outputs with it. "No promotion rule exists for it" and "it delivers nothing until a promotion rule for it satisfies the invariant" no longer hold.

A boundary confirms only the emissions it answers. An emission carries a receipt that its boundary names too: on Claude Code the call's `tool_use_id`, listed in `PostToolBatch`; on Codex the `turn_id`. One whose boundary names only others was lost, as when the owner interrupts, and is emitted again, at most once in an epoch (`docs/hooks.md`, "What a hook cannot see"). Two rare cases are accepted as exceptions to the invariant, because closing them costs more than a chain missed once: a second answer lost for the same version in one epoch, and a hook killed between recording its answer and exiting.

The limit for a chain is the declared limit of the channel it travels on, not one figure. On Claude Code both channels hold 10,000 characters. On Codex, context holds 10,000 bytes and a refusal's reason 11,000 bytes, the 12,000 bytes of a tool output less what Codex's wrapper and Babylon's prefix take.

Only a file write waits for the instructions (ADR 0001, as amended): the invariant holds for writes. A read, a shell command or an MCP call made in the same response as an emission runs without them, which is ADR 0001's accepted risk.

## As built: a chain over the limit

Delivery in parts is not built (#33, closed as not needed: no project's chain is near a limit). A project's missing versions go out whole or not at all. Where they are over the limit, the files are named, every call but a file write goes on, and a file write is refused with a message asking the owner to shorten or split them. `babylon doctor` does not warn before that. A command that touches several projects whose chains do not fit together gets those that fit and the names of the other files, or, where the names leave no room for a chain, one line saying there is more, if it fits; the others come with the next call that touches their project.
