---
status: accepted, amended by ADR 0022
---
# Deliver instructions at first touch, gated by tool class

On a first touch, only a file write (Claude Code's `Write`, `Edit` and `NotebookEdit`; Codex's `apply_patch`, also one it finds inside a shell command) is refused once, with the instruction chain in the refusal, and the retry passes. Every other call, be it a structured read or search, a shell command, an MCP tool or any other tool, runs, and the chain is attached to it as context. Both providers give the model a `PreToolUse` hook's additional context beside the tool's result, after execution, so only a refusal can put instructions in front of a first write. Classifying by tool type is exact, whereas classifying shell commands as read or write is not.

The gate steers agents and does not constrain them (owner's decision, 2026-12-22). Until then every tool but a structured read or search was refused once. Most shell commands and MCP calls change nothing, and on Codex, which reads and searches through the shell, that refused every first touch.

## Considered options

- **Refuse every first touch.** Simplest, but wastes a model round trip on harmless reads. Rejected.
- **Refuse every tool but a structured read or search.** No command runs before the agent has the chain, but nearly every one refused is harmless, and costs a model round trip. Built first, then replaced.
- **Classify Bash commands as read or write,** and refuse the writes. Shell parsing is not exhaustive, so some writes would run anyway and some reads would be refused. Rejected: every command is let through with the chain, and none is classified.

## Consequences

- **Accepted risk.** A shell command, MCP call or other tool that changes something, as an agent's first touch of a project, runs before the agent has seen that project's rules. So do the calls made beside it in the same response. This can happen once per project in each context epoch: from its next response on, the agent has the chain. While a chain is over the context limit, or state cannot be kept, a call gets only the names of its files, each time.
- `Grep` and `Glob` deliver only the repository-root chain, never nested chains, matching Gemini CLI's decision that broad discovery tools must not trigger cascading context floods. `Read` delivers the chain down to the file's directory.
- Prior art agrees on result-attached delivery for reads: Gemini CLI's just-in-time context appends newly discovered `GEMINI.md` files to the read tool's output, and OpenCode attaches unclaimed instruction files when a file is read. Neither refuses writes, so the refusal of a first write is Babylon-specific.
- Hooks fail open by default in both agents. Babylon's enforcement hooks opt in to fail-closed handling; see ADR 0005.

## Amended by ADR 0022

The gate decides by tool class (a structured read, a structured search, a write, a shell command, an MCP tool, any other tool), which each adapter reads from its provider's tool names. Every class but a write is allowed with the chain attached where the tool event can carry context, which it can on both providers. Where it could not, every first touch would be refused once.
