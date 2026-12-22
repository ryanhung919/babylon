---
status: accepted
---
# An operation's targets are its working directory plus the paths it names, with no shell grammar

For `Bash`, MCP and any other tool without a structured path argument, the targets are the hook payload's working directory plus every argument token that, resolved against that directory and canonicalised, lands inside a project or one of its worktrees. Babylon does not parse shell grammar to find targets and does not evaluate expansions. Over-approximation is cheap here: a token that only mentions a repository costs one delivery of a chain the agent probably needs anyway, whereas a parser precise enough to exclude it would still miss paths built at run time.

Such a call is never refused for instructions: it runs with the chain of each target attached (ADR 0001).

## Considered options

- **Working directory only.** Misses `cd ../dragunov && ...` and `git -C`, the common cross-repository forms. Rejected.
- **A real shell parse.** More machinery, and still blind to variables, subshells and scripts. Rejected.

## Consequences

- A path built from a variable, command substitution, a script or a subprocess is not seen. This is a documented best-effort gap, not a guarantee: the command runs with nothing attached.
- A tool call with no path that resolves into a project is a no-op, including most MCP calls.
- Worktree membership comes from the git common directory, not from the path prefix, so a worktree outside the project's directory is still that project (ADR 0006).
- Command policy needs command-position awareness that target resolution does not; that is decided separately.
