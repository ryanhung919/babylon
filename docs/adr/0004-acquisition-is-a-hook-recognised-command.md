---
status: deferred
---
# Acquisition is a hook-recognised command with a participation marker

**Deferred.** Not built while Claude is the only adapter: there a `Read` or `Glob` in the target repository is already an exact acquisition (ADR 0001). The design below stands for a provider without a structured read tool, such as Codex.

`babylon load [path|project]` lets an agent acquire a repository's instruction chain without an unrelated operation. The CLI is stateless: it owns no delivery state and needs no session identity. The `PreToolUse` hook recognises the command, resolves the target, applies the normal delivery rules and emits the chain, then rewrites the command to `babylon load --hook=<outcome> -- '<canonical path>'`. The CLI reports only what that marker says.

## Why a marker

Hooks fail open on Claude by default: a crashing, silent, malformed-output or absent hook lets the command run (verified on 2.1.332). Without a marker the CLI would look successful when no instructions were emitted. With no marker it prints "NOT acquired: no hook participation" and exits non-zero; that was verified for crash, empty output and hook absent. Native fail-closed handling cannot protect against a hook that is entirely absent or disabled, so the marker stays even where fail-closed is configured.

## Rules

- **Grammar.** Only the whole command: `babylon load` plus at most one argument of letters, digits and `._/@+:-`. Compound commands, flags, quotes, `~`, `$`, globs and newlines get no exemption and go through ordinary gating. The accepted grammar is deliberately narrow.
- **Target.** An argument containing `/` or starting with `.` is a path; otherwise it must be a registered alias, and an unknown alias is an error with no fallback. The hook canonicalises (including symlinks) and checks worktree identity from git, not from the path prefix.
- **Rewriting.** The resolved path is always single-quote escaped in the rewritten command, and a path with control characters or invalid UTF-8 is rejected as unresolved, because a restricted original grammar does not make the resolved path shell-safe. The `babylon load` prefix is kept so a user's permission rule such as `Bash(babylon load:*)` still matches.
- **Permissions.** On Claude the hook returns no `permissionDecision`; permission rules are evaluated against the rewritten command (verified), so native handling is intact. Codex accepts `updatedInput` only with `allow`; its source shows `allow` carries no approval or sandbox meaning, so approvals are unaffected there. Codex has no live verification yet.
- **Outcomes.** `emitted`, `already-delivered`, `pending-sibling`, `over-limit`, `unresolved`. `pending-sibling` is pending acquisition, not success, and exits with its own non-zero status. `over-limit` and `unresolved` also exit non-zero, as does "no participation". Exact codes belong to the CLI specification.
- **Claims.** The CLI claims only that the hook participated and what it emitted. It never claims delivery; only the resolver sets Delivered (ADR 0002). Hook participation, emission and verified delivery are three different facts.
- **Not defended.** The marker is unsigned. A model that deliberately forges it is outside Babylon's security boundary; the marker guards against accidents.
- **Diagnostics.** `babylon context inspect` is a separate read-only command that changes no delivery state.

## Consequences

- Claude delivers a hook's `additionalContext` even when the rewritten command is then denied for approval (verified), so delivery does not depend on the command running.
- Codex hooks that rewrite the same command are resolved by "last to complete wins", so another hook can overwrite the marker; the CLI's missing-marker failure covers it.
- Changed instructions, concurrent acquisition, already-delivered chains and compaction are specification acceptance tests for the resolver, not spike work.
