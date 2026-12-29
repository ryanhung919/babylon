---
status: accepted, amended by ADR 0021
---
# The statusline is one shared core with an adapter per provider

The statusline serves Claude Code and Codex, and later providers the owner adds. The providers agree on what the owner wants to see and differ in everything around it. Claude Code runs a command for each render, passes a JSON payload on standard input and shows the ANSI text it prints. Codex 0.179 starts a stdio MCP server, reads one resource from it about once a second while a thread is displayed, passes a thread snapshot with each read, and lays out the JSON UI tree it gets back in its own footer. Their telemetry differs too: Codex reports no prompt-cache expiry and no repository or worktree, only the working directory.

So what the statusline shows, and every rule for showing it, is written once and shared. What touches a provider is a thin adapter.

- **One `statusline` binary, one subcommand per provider.** `statusline claude` renders once and exits. `statusline codex` serves Codex's reads until Codex closes its standard input. The provider is named on the command line, never guessed from the input.
- **The shared core is in the `statusline` crate.** The *readout* holds the values one render shows, each of them possibly unknown. The presentation rules turn a readout, the time and the local timezone into two lines of tokens, each with its tone (default, warning, critical) and its place in the drop order: layout, thresholds, rounding, placeholders, stale quotas, reset times and the stripping of control characters. Every provider shows the same lines by the same rules.
- **An adapter has three parts:** it reads the provider's native telemetry into a readout, carries the provider's transport, and hands the lines to an emitter.
- **Emitters belong to an output medium, not to a provider.** The text emitter writes ANSI text fitted to a width; any provider that runs a command and shows its output uses it, so such a provider needs only a parser. The Codex emitter writes the UI tree.
- **No trait.** The adapters are modules of the same shape. A trait waits until a third provider shows that the shapes agree (ADR 0011).
- **Code both binaries need lives in a `babylon-shared` library crate**, beginning with reading a worktree's git layout: the Codex adapter needs the repository and linked worktree of the working directory, and `babylon`'s resolver already reads the same files. Nothing goes into it that only one binary uses.
- **`babylon install` registers the statusline with each provider found on the machine** and skips one that is not installed. Claude Code: the `statusLine` setting in `~/.claude/settings.json`. Codex: an MCP server entry and `tui.status_line_provider` in `~/.codex/config.toml`. The ownership rules of ADR 0008 apply to both: a value is Babylon's only if what it runs matches exactly (other options in it are the owner's, and install keeps them), a value that is not Babylon's is replaced only with `--replace-statusline`, the original is saved once, and uninstall restores it only while the current value is still Babylon's.
- **Exceptions follow the provider, and the spec names each one.** The Codex process lives as long as Codex keeps it, but blocks on standard input between reads, starts no thread or timer and exits when its input closes. Codex gives no width, so its lines have no drop order. Codex reports no cache expiry, so its second line has no cache group. Codex's repository and worktree are read from the git files of its working directory; nothing else is read from disk.

## Adding a provider

1. Capture real telemetry from the provider as fixtures.
2. Write its adapter: native telemetry to a readout, its transport, and an existing emitter or a new one for a new medium.
3. Add its registration to install and uninstall.
4. Add its case to the performance gate.
5. Add its sources and exceptions to `docs/statusline.md`.

The shared core changes only when a provider reports a value no other does.

## Consequences

- ADR 0011 is amended for the statusline only: Codex gets an adapter and an install path here. Hooks stayed Claude-only until ADR 0021.
- ADR 0013 is amended: a third crate, `babylon-shared`, holds what both binaries share. It was first named `babylon-core` in `crates/core`, and renamed so the crate is not confused with the repository's top-level `core/` folder of shared agent instructions. `statusline` still does not depend on `babylon`, so a broken harness build cannot break the statusline.
- ADR 0008 is amended: install writes `~/.codex/config.toml`, for the statusline only, with the same text-preserving, race-checked edit it uses for Claude's settings.
- ADR 0017's gate applies to a Claude render and to a Codex read on instructions and peak memory, with the same 10 MB peak-memory cap; their wall-clock time is reported with the load average, not gated.
- Babylon's tool appears in Codex's MCP inventory. Whether the model can see it, and what that costs in tokens, is verified before the Codex adapter is built.
