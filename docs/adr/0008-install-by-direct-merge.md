---
status: accepted, amended by ADR 0020 and ADR 0021
---
# Install by direct merge into provider configuration, not as a plugin

`babylon install` merges Babylon's hook entries (and the statusline) directly into `~/.claude/settings.json`. Babylon does not ship a Claude plugin. A plugin would add a second installation and upgrade path (versioned cache copy, reinstall on change) without removing the need to edit `settings.json`, because `statusLine` is a single settings slot that a plugin cannot carry. Verified on Claude 2.1.332: `onFailure: "block"` behaves identically for plugin hooks, so the choice is about maintenance, not capability.

## Consequences

- **One canonical table.** The hook definitions are a table in the Rust implementation. There is no hand-written `hooks.json` to drift from the binary.
- **Stable command, versioned binaries.** Provider configuration points at a stable symlink (`~/.local/bin/babylon`, `~/.local/bin/statusline`), never at a Cargo build artifact or a file in a mutable checkout. A new binary is validated before activation, activated by atomic symlink replacement, and the previous release is retained for rollback. Persisted state that may be incompatible with the binary after an upgrade or rollback is invalidated conservatively, and chains are re-delivered (ADR 0006).
- **Locations.** Fixed paths under the home directory, in the layout `uv` uses on macOS: stable symlinks in `~/.local/bin`, versioned binaries in `~/.local/share/babylon/releases/`, and per-agent state, the registry snapshot and the install record in `~/.local/state/babylon/`. Hooks honour no environment override of these paths, and none contains a space.
- **Ownership by exact managed-command match.** A hook entry is Babylon's only if its command equals one of the exact commands in the table. A prefix test would risk removing unrelated commands. No marker fields are added, because the native schemas reject them. Duplicate Babylon registrations across supported configuration sources are detected and reported.
- **Non-destructive merge.** Unrelated hooks (including the existing sound hooks), settings, permissions, file modes and symlinks are preserved. Unchanged files are not rewritten. Key order and indentation are preserved where cheap, with no extra machinery for cosmetics.
- **Races.** An advisory lock coordinates only Babylon processes; Claude can still rewrite `settings.json` concurrently. The conflict window is kept small: re-read before rename, detect change, retry, validate the result, and keep a recovery backup.
- **Statusline.** A non-Babylon `statusLine` is replaced only with explicit authorization. The original value is saved once and survives repeated installs and upgrades. Uninstall restores it only if the current value is still Babylon-owned, so a statusline the user configured later is never overwritten.
- **Uninstall order.** Hook registrations are removed before the executables they invoke. External-terminal repair and rollback stay the documented recovery path (ADR 0005).
- **Other providers.** No other provider's configuration is modified. Babylon never bypasses native trust mechanisms.

## Scope

Hooks are global, but enforcement is scoped by the operation's actual target, not the session's starting directory.

- A cross-repository operation targeting a project stays governed wherever the session started.
- New-project initialization activates scaffold and command policy in a greenfield directory, before any repository exists there.
- Operations entirely inside unrelated repositories are no-ops by default.
- **Residual limitation:** a fail-closed hook that crashes before it can determine scope may block operations even in unrelated repositories. Babylon does not claim isolation from this failure mode.

## Amended by ADR 0020

Install also registers the statusline with Codex, in `~/.codex/config.toml`: an MCP server entry and `tui.status_line_provider`, under the statusline rules above. Codex is otherwise left alone.

## Amended by ADR 0021

Install also merges Babylon's hook entries into `~/.codex/hooks.json`, under the rules above, with its group last in each event's list. It writes no trust record: approving the entries in Codex stays the owner's.
