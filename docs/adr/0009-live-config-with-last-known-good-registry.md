---
status: accepted
---
# Read configuration live from the canonical root, with a last-known-good registry snapshot

Installed binaries live outside any checkout (ADR 0008). Configuration and templates stay in the Babylon repository and are read live, because they change often and embedding them would force a rebuild per edit. A malformed `projects.toml`, for example from an interrupted agent edit, would otherwise make every enforcement hook fail closed (ADR 0005), including for the edit that repairs it. A last-known-good snapshot of the registry prevents that. It is a correctness and availability fallback, not a performance cache.

## Root discovery

`babylon install` writes an install record holding the canonical Babylon checkout, resolved from the main worktree, plus the installation identity. Only the binaries read it. `BABYLON_ROOT` is honoured only for explicit test or development invocations, and production enforcement hooks never accept an arbitrary root override. Babylon's canonical checkout is always in enforcement scope, independent of registry membership.

## Snapshot

- Installation writes the first validated snapshot. After that it is replaced atomically only when the content hash of a fully validated registry (TOML syntax and registry semantics) changes. The unchanged hook path performs no write.
- Exactly one snapshot is kept, tagged with its configuration schema version and installation identity. Concurrent hooks cannot replace a newer validated snapshot with an older observation (compare-and-replace on a monotonic generation or hash).
- If the live registry is invalid or inaccessible, hooks use a compatible snapshot. They return to the live registry automatically once it is repaired.
- If neither is usable, or the snapshot's schema or installation identity is incompatible (after an upgrade, rollback or branch change), enforcement hooks fail closed under ADR 0005. An incompatible configuration or snapshot is never read as valid.
- A rollback does not leave the hooks on the snapshot of the release it leaves. It writes the first snapshot of the release it returns to from the live registry. When the live registry is invalid, it carries the snapshot in place over under the new installation identity, provided that release accepts the registry the snapshot holds, and says the registry needs repair. Only when neither can be done do the hooks fail closed, and rollback says that too.

## Degraded operation

Using the snapshot is degraded enforcement, not equivalent to a valid registry. The snapshot preserves the last validated registry and cannot account for entries that were never validated. Projects found by location (ADR 0018) need no snapshot. Repositories that are not projects are not blocked because the registry is degraded.

Registry-mutating operations (`babylon add` and `rm`) never modify a stale snapshot and never overwrite a malformed live file. They report the error and require repair.

The degradation is announced through the lifecycle path and `babylon doctor`, including when it begins mid-session. The warning is not repeated in every tool result.

## Isolation of other configuration

The snapshot mechanism is not extended to other files. Each operation loads only what it needs. Context resolution and command policy need the registry. Scaffolding also needs templates, and invalid templates block only provisioning. There is no standards file (ADR 0012). The statusline reads no Babylon configuration (see `docs/statusline.md`).

## Branches

The canonical checkout is the live source and worktrees are the normal development mechanism. `babylon doctor` may report an unexpected branch. Hooks do not check branches. There is no bypass file, daemon, database or configuration watcher.
