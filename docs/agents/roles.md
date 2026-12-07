# Babylon agent roles

Edit role descriptions, prompts, and requirements in [the role catalog](roles.toml). Run `uv run scripts/sync_agents.py` and include the generated [Claude](../../.claude/agents/) and [Codex](../../.codex/agents/) role files in the same change. Run `uv run scripts/sync_agents.py --check` to detect missing, stale, or orphaned files.

Model tiers map to harness-specific model names in [the generator](../../scripts/sync_agents.py). Add a renderer there to support another harness.

Codex discovers the roles from `.codex/agents/` when started in the trusted project. Ask it to delegate to a named role. The [project config](../../.codex/config.toml) caps concurrent subagents at three.

Claude creates a worktree for implementer roles through `isolation: worktree`. Codex subagents inherit the session's working directory. Start a Codex session in the assigned ticket worktree (`codex -C <ticket-worktree>`) before dispatching an implementer, and give it the ticket number, worktree path, ticket branch and integration branch. For parallel tickets, use separate sessions in their respective worktrees. [Claude Code isolation](https://code.claude.com/docs/en/sub-agents#write-subagent-files) · [Codex subagent working directory](https://github.com/openai/codex/issues/18969)

Claude's reviewer disables editing tools. The Codex reviewer follows the same no-edit instruction while retaining shell access for `just check`. Its filesystem permissions come from the parent session. Review in a dedicated checkout if the checks need to write build artifacts. [Codex role settings](https://learn.chatgpt.com/docs/agent-configuration/subagents#custom-agent-file-schema)
