---
status: accepted, amended by ADR 0022
---
# Deliver instructions at first touch, gated by tool class

On a first touch, structured read tools (Claude `Read`, `Grep`, `Glob`) are allowed and the instruction chain is returned with the result; every other tool (`Bash`, `Edit`, `Write`, `apply_patch`, MCP, NotebookEdit) is refused once with the chain in the refusal, and the retry passes. Claude delivers `PreToolUse` additional context beside the tool result, after execution, so only a refusal can put instructions in front of a first write; classifying by tool type is exact, whereas classifying shell commands as read or write is not.

## Considered options

- **Refuse every first touch.** Simplest, but wastes a model round trip on harmless reads. Rejected.
- **Classify Bash commands as read or write.** Lower friction, but shell parsing is not exhaustive and a misclassified write would run unguarded. Rejected.

## Consequences

- Codex has no read tool (reads go through `Bash`), so every first touch there is refused once.
- `Grep` and `Glob` deliver only the repository-root chain, never nested chains, matching Gemini CLI's decision that broad discovery tools must not trigger cascading context floods. `Read` delivers the chain down to the file's directory.
- Prior art agrees on result-attached delivery for reads: Gemini CLI's just-in-time context appends newly discovered `GEMINI.md` files to the read tool's output, and OpenCode attaches unclaimed instruction files when a file is read. Neither refuses writes, so the refusal path is Babylon-specific.
- Hooks fail open by default in both agents. Babylon's enforcement hooks opt in to fail-closed handling; see ADR 0005.

## Amended by ADR 0022

The gate decides by tool class (a structured read, a structured search, a write, a shell command, an MCP tool, any other tool), which each adapter reads from its provider's tool names. A read or search is allowed with the chain attached only where the tool event can carry context. Codex declares no read or search class, so every first touch there is refused, as the consequence above already says.
