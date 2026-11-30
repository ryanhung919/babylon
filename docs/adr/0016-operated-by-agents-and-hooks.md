---
status: accepted
---
# Babylon is operated by agents and hooks, never by hand

The owner develops with an agent as usual and never runs a Babylon command. Every command is invoked by an agent or applied by a hook, and the harness is silent when nothing is wrong. A tool the owner has to remember to run would be skipped, which defeats a harness whose purpose is to stop relying on memory, the owner's or the model's.

## Consequences

- **Every command is non-interactive.** No command prompts; every choice is a flag, so an agent can run it unattended.
- **Agents learn commands from context Babylon supplies**, such as the project index, not from the owner.
- **Health is surfaced, not polled.** Session start reports in one line a degraded registry, a broken installation, an installed binary older than the checkout, or a Claude Code version Babylon has not been verified against. `babylon doctor` gives the detail when an agent asks for it.
- **Housekeeping is automatic.** Stale state is removed at session end and pruned at session start (ADR 0006).
- **Installing after a change to Babylon is an agent step**, the last step of the work that changed it.
- **One exception.** A broken Babylon blocks the agent's own tools (ADR 0005), so recovery is a single command the owner runs from a terminal. Validating a binary against the contract tests before it is activated (ADR 0008) keeps that rare.
