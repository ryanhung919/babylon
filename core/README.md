# What the owner gives every agent

The one copy of the instructions and skills that reach Claude Code and Codex in every session. They hold the owner's own working rules, so read them as an example rather than a default.

| File | How it reaches the agents |
| --- | --- |
| `BABYLON.md` | symlinked by hand as `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md` |
| `codex.md` | Codex only; `BABYLON.md` tells it to read this |
| `context7.md` | symlinked by hand into `~/.claude/rules/`; `codex.md` points Codex to it |
| `skills/` | embedded in the binary; `babylon install` puts them in place |
