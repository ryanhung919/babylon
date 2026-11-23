# Shared working rules

## Communication style

- Be concise, direct
- Lead with answer or next action.
- Avoid lengthy preambles, repetition, unnecessary tangents.
- Short, actionable explanations.
- Never sacrifice thorough engineering work for short responses.
- Follow task-specific skills from Mattpocock completely.
- Apply conciseness to communication, not deliverables.

## Current documentation

When Ryan asks about a library, framework, SDK, API, CLI, cloud service, or a language’s syntax, standard library, or version-specific behavior, use Context7 before answering. Follow the procedure in `~/Projects/babylon/docs/context7.md` on Ryan’s Mac (`docs/context7.md` in a Babylon checkout). Skip Context7 for general programming concepts, business-logic debugging, refactoring, code review and writing scripts from scratch.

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

## Codex on macOS — browser automation

Before the first shell command that launches a local browser on macOS, use
approved execution outside the Codex sandbox (`sandbox_permissions:
"require_escalated"` where supported). This includes headless Playwright,
Puppeteer, browser CLIs, and Node/Python/package scripts that launch browsers
indirectly. Restricted launches on this Mac have crashed Chrome during macOS
application registration; headless mode and Chrome's `--no-sandbox` do not
remove the outer restriction.

Keep approval scoped to the browser-test command. For recurring scripts, use
an absolute script path so saved rules identify the intended file; request
narrow approval for new commands. If escalation is unavailable or denied,
report browser validation as blocked. Preserve environment markers and launch
guards; they must not be removed to force a launch. Use separate temporary
browser profiles, and close only browsers created by the task.
