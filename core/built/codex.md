<!-- Built from core/agents.toml. Edit core/BABYLON.md or core/parts/, then run `just rules`. -->

# Shared working rules

## Communication style for text outputs & gh commits

- Be concise: lead with the answer or next action, then only what the reader needs.
- This covers communication. Engineering work and deliverables stay complete.
- Write a file comment only for what the code can't show.
- Follow task-specific skills from Mattpocock completely.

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
- **Checks.** Where a repository has a `check` task, run it with `babylon verify`.
- **Edits in a shell.** Start a multi-step command that edits files with `set -e`, so a failed
edit stops the steps after it.

## Grimoire — Autonomous Knowledge

Grimoire (`~/Obsidian/Grimoire`) is the shared, long-term
engineering knowledge base. Keep native agent memory separate;
never mirror it into Grimoire.

- When a past decision, preference or lesson could change your next
action, and for any Grimoire question, run
`grimoire recall "distinctive words"`, once per task and in each
subagent. Reuse the passage. Skip unrelated tasks.
- When you find a root cause, settle a decision or finish a ticket, ask
whether a verified, non-obvious lesson would help another project or
session. If so, save it then, without interrupting the task or asking:
`grimoire save "Folder/Note.md" --heading "Claim" --source "repo@commit"
--applies "versions, conditions" <<'EOF'` and the lesson. It applies at
once. The `grimoire-maintenance` skill covers rewrites, new notes and
what to keep out.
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
- In every brief, name the scope and a finish line: the command that
must pass or the exact facts to report. Set thoroughness with the effort
level, not with words such as "be careful" or "double-check".

## Git

- Follow the repository's commit convention; where it states none, use Conventional Commits.
- Never change the Git identity.

## Repository instructions

- When Babylon is not active (no project index at session start), read a repository's own `AGENTS.md` or `CLAUDE.md` before working in it.

# Context7

Use the `ctx7` CLI to fetch current documentation whenever the user asks about a library, framework, SDK, API, CLI tool, or cloud service — even well-known ones like React, Next.js, Prisma, Express, Tailwind, Django, or Spring Boot. This also applies to questions about a language’s syntax, standard library, or version-specific behavior. This includes API syntax, configuration, version migration, porting code between libraries, platforms, or SQL dialects, library-specific debugging, setup instructions, and CLI tool usage. Use even when you think you know the answer — your training data may not reflect recent changes. Prefer this over web search for library docs.

Do not use for: refactoring, debugging, or reviewing code that does not depend on a library or platform API, or general programming concepts.

## Steps

1. Resolve library: `npx ctx7@latest library <name> "<what to look up>"` — use the official library name with proper punctuation (e.g., "Next.js" not "nextjs", "Customer.io" not "customerio", "Three.js" not "threejs")
2. Pick the best match (ID format: `/org/project`) by: exact name match, description relevance, code snippet count, source reputation (High/Medium preferred), and benchmark score (higher is better). If results don't look right, try alternate names or queries (e.g., "next.js" not "nextjs", or rephrase the question)
3. Fetch docs: `npx ctx7@latest docs <libraryId> "<what to look up>"` — run a separate `docs` command per distinct concept if the question spans multiple topics, unless it's about how they interact
4. Answer using the fetched documentation

You MUST call `library` first to get a valid ID unless the user provides one directly in `/org/project` format. Be specific about what to look up in the library's documentation — specific and detailed queries return better results than vague single words, but keep each query to a single concept unless the question is about how concepts interact; combined multi-topic queries dilute ranking and return shallow results for each topic. Do not run more than 3 commands per question. Do not include sensitive information (API keys, passwords, credentials) in queries.

If the user's project or question names a version, pass it with `--tag` (e.g., `--tag 15.4.3`, or `--tag ^15.4.3` as written in package.json), even when `library` does not list it.

If a command fails with a quota error, inform the user and suggest `npx ctx7@latest login` or setting `CONTEXT7_API_KEY` env var for higher limits. Do not silently fall back to training data.

# Codex

## Context7 in the sandbox

Run Context7 CLI requests outside Codex's default sandbox. If a Context7 CLI command fails with DNS or network errors such as ENOTFOUND, host resolution failures, or fetch failed, rerun it outside the sandbox instead of retrying inside the sandbox.

## Browser automation

Before the first shell command that launches a local browser on macOS, directly or through a script, read and follow `~/.codex/skills/macos-browser-launch/SKILL.md` and use approved execution outside the sandbox.
