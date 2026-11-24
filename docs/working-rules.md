# Shared working rules

## Communication style for text outputs & gh commits

- Be concise, direct
- Lead with answer or next action.
- Avoid lengthy preambles, repetition, unnecessary tangents, and file comments
- Short, actionable explanations.
- Never sacrifice thorough engineering work for short responses.
- Follow task-specific skills from Mattpocock completely.
- Apply conciseness to communication, not deliverables.

## Grimoire — Autonomous Knowledge

Grimoire (`~/Obsidian/Grimoire`) is the shared, long-term
engineering knowledge base. Keep native agent memory separate;
never mirror it into Grimoire.

- Use `grimoire-recall` for explicit Grimoire questions and once per task
  when prior knowledge could change your next action. Reuse the cited passage.
  Skip unrelated tasks.
- After substantive work, assess whether a verified, non-obvious,
  reusable principle, decision, trade-off, or lesson emerged.
  If so, autonomously use the `grimoire-maintenance` skill
  to integrate it. Skip otherwise; do not interrupt the task.
- Prefer updating existing knowledge over creating notes.
  Never store secrets, speculative claims, or unauthorized
  confidential information.
- Current code, tests, and authoritative documentation take
  precedence over conflicting or stale Grimoire knowledge.
- Ask before destructive or sensitive changes. Respect
  workspace permissions.

## Agent Delegation

- Delegate only independent, well-scoped work that benefits
  from parallelism or isolated context.
- Optimize for total token usage, not just parent context.
- Avoid subagents for trivial tasks, sequential dependencies,
  or overlapping file edits.
- Keep architectural decisions and integration with the parent.
- Use subagents selectively for independent research,
  implementation, testing, or review.

## Tools

- use uv, fnm, pnpm
