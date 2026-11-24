---
name: macos-browser-launch
description: Use before Codex runs a shell command that launches a local browser on macOS, including headless tests and scripts that start a browser indirectly.
---

# Launch a local browser on macOS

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
