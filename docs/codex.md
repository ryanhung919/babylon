# Codex startup

At session start, read and apply the shared instructions at `~/Projects/babylon/docs/working-rules.md`, including when working outside Babylon.

## Context7

For questions about libraries, frameworks, SDKs, APIs, CLI tools, cloud services, or a language’s syntax, standard library, or version-specific behavior, follow `~/Projects/babylon/docs/context7.md` before answering.

Run Context7 CLI requests outside Codex's default sandbox. If a Context7 CLI command fails with DNS or network errors such as ENOTFOUND, host resolution failures, or fetch failed, rerun it outside the sandbox instead of retrying inside the sandbox.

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
