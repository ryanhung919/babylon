---
status: accepted
---
# New projects are scaffolded by the official initializer plus additive overlays, with `just` and `lefthook` as uniform entry points

`babylon init` provisions one profile per run: Python (uv), TypeScript (pnpm) or Rust (cargo), plain or with FastAPI or Next.js. It runs the stack's official initializer first, then applies overlays that only add. Babylon maintains no complete project templates and never merges structured files itself, so a framework's own defaults stay authoritative and there is little to keep current.

## Rules

- **Additive only.** An overlay adds a whole file when it is missing and never overwrites one. Dependencies and scripts go in through the package manager's own commands.
- **Check before acting.** Every step tests for its own result first, so a rerun resumes an interrupted run and `--dry-run` prints the same steps without acting. An interrupted run leaves a marker; a directory with a manifest and no marker is refused.
- **No adoption.** Applying these standards to an established repository is not built. It is designed when a real migration appears.
- **`just` is the entry point in every stack.** `just setup` must work before the stack's own toolchain exists, which package-manager scripts cannot do, so the brief's rule against a task runner added for uniformity alone does not apply. A `justfile` is preferred to a `Makefile`. Every project gets `setup`, `dev`, `check`, `fmt`, `lint`, `test` and `build`. TypeScript keeps its `package.json` scripts, which frameworks expect, and its recipes delegate to them.
- **`just setup` is the one provisioning path.** It checks each tool the project needs, lists what is missing, installs it through that tool's official installer without prompting and never with `sudo`, installs dependencies and activates Git hooks. `babylon init` writes the `justfile` and then runs `just setup` itself instead of repeating those steps, so the contributor path is exercised on day one. `just` is the single prerequisite, named in the README.
- **`lefthook` runs Git hooks** in every stack, installed as a machine tool by `just setup`. Hooks run fast staged-file lint and format checks; type checks and tests stay in CI. A contributor without `lefthook` can still commit.
- **CI** is one GitHub Actions workflow that calls `just check`, so local and CI checks cannot drift. `babylon init` runs `just check` once to verify its own work.
- **One profile per run.** A second stack inside an existing project is ordinary development; mixed-stack provisioning is deferred.
- **The whole pipeline runs by default.** `init` creates a repository on `main` with repo-local `push.autoSetupRemote`, provisions, verifies with `just check`, makes the initial commit, creates a private GitHub repository through `gh` and pushes. The first commit is therefore a verified scaffold and everything after it is real work. `--local` stops before any GitHub step, and no commit is made if verification fails. There is no flag for a public repository, visibility is never changed, and signing and identity settings are never touched. Running `babylon init` is the authorization for a private remote; this replaces the brief's rule that each remote step be authorized separately.
- **An agent learns of `init` three ways.** The project index carries the one command that creates a project, so it is in context in every session. The `project-bootstrap` skill supplies the workflow for choosing a profile. The redirect below is the backstop.
- **No version is written into Babylon.** Neither its code nor an overlay names the version of a tool, a language or an action. A run asks each one's own source for the latest stable release, never a prerelease, and the project records what it got in its own files (the lockfile, `.python-version`, `.node-version`, `rust-toolchain.toml`, the CI workflow), so the project stays reproducible. A rerun keeps what is recorded, a dry run says "the latest", and a source that cannot be reached stops the run. A release that breaks an overlay's configuration shows in the check before the first commit. An installed `uv` knows only the Pythons of its own release day, so `init` runs `uv@latest` through it and leaves the installed one alone.
- **A profile can refuse a name** its projects could not work with, before anything is created. Python's own keywords and standard library, and the packages the development tools resolve to, are asked for at that time too, so a dry run does not refuse one.
- **Profile tools.** Python: `uv`, `ruff`, `ty` and `pytest`; `ty` replaces the brief's `mypy`. TypeScript: `pnpm`, `oxlint`, `oxfmt`, `tsc`, `vitest` and a `.node-version` for `fnm`. Rust: as ADR 0014.
- **Location.** A new project is created directly under the projects root, which makes it a project with no registry change (ADR 0018).
- **Hand scaffolding is redirected.** In a greenfield directory, the projects root included, an initializer command (`uv init`, `cargo new`, `cargo init`, `pnpm init`, `pnpm create`, `npm init`, `npm create`, `yarn create`) is refused with the `babylon init` command to run, and so is a write that creates a manifest at the root of a direct child of the projects root, by a provider's write tool. The initializer or the manifest gives the profile, and the folder the name where `babylon init` takes it. `git init` alone and `npx`, whatever it runs (ADR 0012), are not redirected, and neither is any other write. A repository that has a commit is existing work and is left alone. A folder that the same line makes counts as if it were there (ADR 0012). A hook never provisions anything itself.

## Consequences

- A provisioned project owns everything it was given and works without Babylon.
- Supporting another framework means adding an overlay, not a template tree.
- Inside an existing project nothing is redirected: a new nested package is ordinary development.
- Existing repositories are not given `just` or `lefthook`. Babylon itself is, as the first Rust project.
- Babylon ships no shared language guidance. Tool configuration lives in each repository and semantic guidance in each repository's own instructions.
