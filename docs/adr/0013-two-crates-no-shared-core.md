---
status: accepted, amended by ADR 0020
---
# One Cargo workspace with two crates and no shared core

The workspace has two members: `crates/babylon`, which builds the `babylon` binary, and `crates/statusline`, which builds the `statusline` binary. Each binary takes its crate's name. There is no `babylon-shared` library. The statusline reads only its stdin payload and environment (see `docs/statusline.md`): no registry, no configuration and no git state. With nothing shared, a core crate would be an abstraction without a second user, and would couple the statusline's build to harness code it must stay independent of.

## Consequences

- Neither crate depends on the other, so a broken harness build cannot break the statusline.
- A core crate is extracted when a second crate actually needs the same code, not before. That happened with ADR 0020: `crates/shared` builds the library `babylon-shared`, which both binaries use and which depends on neither, nor on anything outside the standard library.
- Shared dependency versions and lint settings live in the workspace manifest.

## Amended by ADR 0020

The Codex statusline adapter needs the repository and worktree of its working directory, which `babylon`'s resolver already reads: the second user this ADR waited for. A third crate, `babylon-shared`, holds code both binaries use. `statusline` still does not depend on `babylon`.
