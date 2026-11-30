---
status: accepted
---
# Projects are discovered by location; the registry lists only what location cannot tell

Any git repository directly under the projects root is a project, with its folder name as its ID and no entry anywhere. An explicit list would need someone to run `babylon add` after every clone and to commit a registry change after every `babylon init`, and the owner never runs Babylon commands (ADR 0016). The registry, `config/projects.toml`, therefore holds only three things: projects that live outside the projects root, per-project overrides, and folders to ignore.

## Considered options

- **An explicit list of every project.** Precise, but a cloned repository stays unknown until registered, and each new project leaves an uncommitted change in Babylon. Rejected.
- **A hook that appends to the list on first touch.** Keeps the list but writes to a tracked file from a hook and still leaves changes to commit. Rejected.

## Consequences

- A repository cloned into the projects root is recognised at once: its instruction chain is gated and its own package manager enforced (ADR 0012). Cloning into the projects root is the act of trust; the ignore list is the way out.
- `babylon init` changes nothing in Babylon's repository.
- Worktrees belong to their project through the git common directory, wherever they are on disk (ADR 0006).
- An ignored folder is neither a project nor a greenfield directory. `dragunov-archive-20261116` and `dragunov-worktrees` are ignored at launch; the worktrees inside the latter still belong to Dragunov.
- A registry entry for a repository inside the projects root is an override: it can rename the project, describe it, or fix its package manager. Base is listed this way so its ID is `omnis`.
- A project's one-line description in the project index comes from the registry when given, otherwise from the repository's own manifest, otherwise it is omitted.
- `babylon add` and `rm` exist for agents to list or drop a repository outside the projects root. Nodal and Argus are listed at launch.
- The last-known-good snapshot (ADR 0009) still protects the registry file. Discovery by location reads the filesystem and needs no snapshot.
