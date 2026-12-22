# Shared working rules

## Communication style for text outputs & gh commits

- Be concise, direct
- Lead with answer or next action.
- Avoid lengthy preambles, repetition, unnecessary tangents, and file comments
- Short, actionable explanations.
- Never sacrifice thorough engineering work for short responses.
- Follow task-specific skills from Mattpocock completely.
- Apply conciseness to communication, not deliverables.

## Engineering principles for code and tests

- **Reuse.** Look for an existing implementation before adding code or a test helper.
Give shared behavior one clearly named implementation in the module that owns it.
Derive expected test results independently of the implementation under test.
- **Shared behavior.** When a request names an existing example or asks for shared
behavior, trace the target and reference to their common owner before editing.
Verify the change in the target and one other consumer. Express genuine
per-consumer differences through the owner's existing inputs.
- **Concurrency.** Use bounded async concurrency for independent I/O when overlap helps.
Preserve ordering where correctness depends on it. Test cancellation, failure
handling, and concurrency limits deterministically.
- **Performance.** Choose algorithms and data structures for the expected input size,
time complexity, and memory cost. Profile bottlenecks, benchmark hot paths on
representative workloads, and verify optimized results against an independent
reference. Define and enforce performance budgets, including p99 latency targets,
in the repo that owns the workload.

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
implementation, testing, or review, max 3 at a time.

## Tools

- use uv, fnm, pnpm

## Git

- Follow the repository's commit convention; where it states none, use Conventional Commits.
- Add no AI attribution to commits or pull requests.
- Never change the Git identity.

## Harness-specific instructions

- When operating under Codex, also read and apply  
`~/Projects/babylon/core/codex.md`.
- When Babylon is not active (no project index at session start), read a repository's own `AGENTS.md` or `CLAUDE.md` before working in it.
