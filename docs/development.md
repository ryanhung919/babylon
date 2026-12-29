# Working on Babylon

## The one prerequisite: `just`

[`just`](https://just.systems) is a command runner: the `justfile` in this folder lists named recipes, and `just <recipe>` runs one. Install it with Homebrew:

```sh
brew install just
```

Babylon supports macOS on Apple Silicon. `just setup` installs six of its tools with Homebrew; Homebrew's own installer asks for your password, so `just setup` never installs Homebrew itself.

## Getting started

```sh
just setup   # once per machine: install the toolchain and tools
just check   # build everything and run every check CI runs
```

`just setup` never prompts and never uses `sudo`. Every step checks first, so running it again changes nothing.

## What `just setup` installs and changes

| What | Where | Why |
| --- | --- | --- |
| `rustup`, the official Rust toolchain manager, with its *minimal* profile | `~/.cargo/bin/` and `~/.rustup/` | Installs and switches Rust versions. |
| The Rust version pinned in `rust-toolchain.toml`, with `clippy` and `rustfmt` | `~/.rustup/toolchains/` | The compiler (`rustc`), the build tool (`cargo`), the linter and the formatter. About 0.5 GB. |
| `cargo-nextest`, `fnm`, `hyperfine`, `lefthook`, `pnpm` and `uv` | Homebrew (`/opt/homebrew/`) | Test runner, benchmarking tool, Git hook runner, the runner of the Python scripts (`uv`) and what the tests of `babylon init` create projects with, installed as prebuilt binaries. |
| One setting in the user-level Cargo configuration | `~/.cargo/config.toml` | Sends build files to one central folder (see below). If you already have this file, only that one setting is added; nothing else in it changes. |
| Git pre-commit and commit-msg hooks | `.git/hooks/pre-commit`, `.git/hooks/commit-msg` | Run `lefthook` before each commit and on its message (see below). |

When `rustup` is installed for the first time, its installer also adds one line, `. "$HOME/.cargo/env"`, to your shell start-up files (`~/.zshenv`, `~/.profile`, `~/.bash_profile` if it exists, and `~/.tcshrc`) so that `cargo` and `rustc` are on your `PATH` in new terminals. Recipes in the `justfile` find them even before you open a new terminal.

`rustup` installs no default Rust version. Each Rust project names its own version in a `rust-toolchain.toml`, and `rustup` installs that version the first time you build the project.

## Everyday commands

| Command | What it does |
| --- | --- |
| `just check` | Everything CI runs: the format check, `clippy` with every warning treated as an error, and the tests. The end-to-end tests are left to CI and `just e2e`. Run it before saying a change is ready. It runs `just prune-builds` first. One runs at a time over all worktrees: another waits, and says so. |
| `just checked` | Whether `just check` already passed on the code of the commit checked out, so a reviewer need not run it again. |
| `just prune-builds` | Removes the build folders under `~/.cargo/build/` of workspaces that are gone (a removed worktree or scratch clone), and those of this project's builds unused for three days that name no workspace. It never removes the current workspace's, nor another project's, and prints one line with the count and the space freed. It also removes the scratch folders that killed or failed tests left in the temporary folder, once three days old. `just check` and `just install` run it first. |
| `just fmt` | Reformats all Rust code in place. |
| `just lint` | Runs `clippy`, Rust's official linter, over every crate and its tests. |
| `just test` | Runs every test with `cargo-nextest`, with only the folders of `cargo`, `just` and `git` and the system's on `PATH`, so a test that needs a program of the machine's, such as `claude`, fails here as it would in CI. The tests of `babylon init` run the real `uv`, `fnm`, `pnpm` and `lefthook` and need the network, since a new project gets the latest versions; what `uv`, `fnm` and `pnpm` download, Python and Node included, is kept in the build folder. A Rust project is tested with the toolchain that builds Babylon, so none is downloaded. `just test-one` and `just stress` do the same. |
| `just e2e` | Runs the end-to-end tests of `babylon init`: each creates a project in a temporary home directory with the machine's own `uv`, `fnm`, `pnpm`, `cargo`, `just`, `git` and `lefthook`, and judges its files, its check, its first commit and its hooks. It needs the network, and fails when it ran no test. `just check` runs it in CI (`CI` set) and otherwise prints a line saying it was left out. |
| `just ticket-size <issue>` | Reads the issue's acceptance criteria with `gh` and fails, saying to split the ticket, when there are more than 12 or they name more than two commands (`babylon <command>`, `just <recipe>`, not counting `just check`): more than one implementer took such a ticket. The orchestrator runs it before giving a ticket to an implementer. |
| `just build` | Builds optimised release binaries into `target/release/`. |
| `just bench` | Measures the no-op hook against the committed baseline and fails on a regression (see [Reading the benchmark output](performance.md#reading-the-benchmark-output)). |
| `just bench-baseline` | Records the current measurements as the new baseline. Run it only when a change to the hook's cost is deliberate, then commit the file. |
| `just live` | Runs the live suite against every installed provider, or only the one named (`just live claude`, `just live codex`). It costs tokens, so `just check` never runs it (see [The live suite](upkeep.md#the-live-suite)). From a worktree on another commit than the main checkout's it stops at once, since the health check compares the build with the main checkout. |
| `just install` | Builds a release, runs `just check` and the instructions-and-memory part of the performance gate, then runs `target/release/babylon install --launchd`, which also loads the upkeep job (see [Installing and uninstalling](installing.md#installing-and-uninstalling)). Any step failing stops the rest. It does not gate on time. |
| `just uninstall` | Runs `~/.local/bin/babylon uninstall --launchd`, or the checkout's `target/release/babylon` (building it) when Babylon is no longer installed, so a job launchd still holds is unloaded even then. It takes the managed hook entries out first, then unloads the upkeep job and removes its file, then removes the programs and everything else install added. |

Run `just` on its own to list the recipes.

## Before each commit

`lefthook` checks the files you are committing. *format* checks that staged Rust files are formatted (fix with `just fmt`). *lint* runs `just lint` when a staged file could change its result: `clippy`, with no function over 100 lines; no Rust file over 40,000 bytes; no ticket number in a product code comment; agent role files that match `docs/agents/roles.toml`; and no term `GLOSSARY.md` says to avoid in a file under `crates/`. *glossary* and *roles* run their check alone when a staged file it reads changes. Tests stay in `just check`, which runs `lint` too.

Then *message* checks the commit message: a Conventional Commit title (`type(scope): subject`; a merge is titled `merge: …`, never git's "Merge branch …") and no line crediting an AI. On a machine without `lefthook`, commits still go through, just unchecked.

## Where build files live, and reclaiming disk space

Compiling Rust produces two kinds of files:

- **Intermediate build files**: compiled dependencies and incremental-compilation caches, the bulk of the disk use. They go to one central folder for every Rust project on the machine: `~/.cargo/build/`, with one sub-folder per workspace.
- **Final binaries**: the programs themselves. They go to `target/` inside this repository, which Git ignores.

Everything in both folders is rebuilt on the next build, so deleting them is always safe:

```sh
rm -rf ~/.cargo/build   # intermediate files for every Rust project at once
cargo clean             # this repository's target/ folder
```

The toolchain itself lives in `~/.rustup/`. `rustup self uninstall` removes `rustup`, every toolchain and `~/.cargo/` entirely. Cargo prunes its own download cache automatically.

## Repository layout

```text
Cargo.toml            the workspace: shared versions, lints and release settings
Cargo.lock            exact dependency versions, committed
rust-toolchain.toml   the exact Rust version this repository builds with
crates/babylon/       the babylon binary
crates/statusline/    the statusline binary
crates/shared/        babylon-shared, the library both binaries use: reading a worktree's git layout
crates/babylon/benches/ the performance gate (hook.rs) and its committed baseline.toml
config/projects.toml  the registry: projects outside ~/Projects, overrides, ignored folders
core/                 the instructions and skills the owner gives every agent
docs/                 decisions (adr/), agent workflow (agents/) and reference
justfile              setup, check, fmt, lint, test, build, bench, install and uninstall recipes
lefthook.yml          the pre-commit and commit-msg checks
scripts/setup.sh      what `just setup` runs
scripts/check-*.sh    the glossary and commit message checks
```

## Rust terms used here

- **Toolchain**: one Rust version's set of programs, mainly `rustc` (the compiler) and `cargo`, plus optional *components* such as `clippy` and `rustfmt`.
- **`rustup`**: installs toolchains and picks the right one for each folder, using its `rust-toolchain.toml` when there is one. Its *minimal profile* installs only the compiler, `cargo` and the standard library, without offline documentation.
- **Cargo**: Rust's build tool and package manager. `Cargo.toml` is a *manifest*, describing what to build.
- **Crate**: one unit of compilation. A *binary crate* builds one program; a *library crate* builds code other crates use, and no program of its own. This repository has three: the binary crates `babylon` and `statusline`, and the library crate `babylon-shared`.
- **Workspace**: several crates built together, sharing one `Cargo.lock` and one set of settings in the top-level `Cargo.toml`. Both binaries use `babylon-shared` for what they share, so far reading a worktree's git layout; `statusline` does not depend on `babylon`, so a broken harness build cannot break the statusline ([ADR 0013](adr/0013-two-crates-no-shared-core.md), amended by [ADR 0020](adr/0020-statusline-shared-core-and-provider-adapters.md)).
- **Dependency** and **lockfile**: a dependency is another crate this code uses. `Cargo.lock` records the exact version of each, so every build uses the same ones. It is committed to Git.
- **Edition**: a set of Rust language rules chosen per crate. This repository uses the 2024 edition, the newest.
- **Lint**: a warning about code that compiles but is likely wrong or unclear. `clippy` adds hundreds beyond the compiler's own.
- **Release profile**: the settings for optimised builds. Here it turns on *link-time optimisation* (optimising across all the code at once), uses *one codegen unit* (compiling the program as one piece, which is slower to build but produces faster code), makes a *panic* (Rust's crash on an unrecoverable error) *abort* the process at once, and *strips* debugging symbols. The result is small binaries that start fast.
- **Benchmark**: a program that measures how fast or how large another program is, instead of checking what it does. `cargo bench` builds and runs the ones listed under `[[bench]]` in a crate's `Cargo.toml`. Babylon's has `harness = false`: the *harness* is the test framework Cargo wraps around a program by default, and this one supplies its own `main` instead.
