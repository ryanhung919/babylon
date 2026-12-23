# Babylon

The development control plane for independent repositories worked on by coding agents. It runs inside the agents' hooks and decides which repository instructions apply to what an agent is doing. Vocabulary is in [`GLOSSARY.md`](GLOSSARY.md) and decisions in [`docs/adr/`](docs/adr/).

Babylon is written in Rust. It is the first Rust project on this machine, so its setup is the convention later Rust projects follow ([ADR 0014](docs/adr/0014-rust-toolchain-and-build-layout.md)).

## The one prerequisite: `just`

[`just`](https://just.systems) is a command runner: the `justfile` in this folder lists named recipes, and `just <recipe>` runs one. Install it with Homebrew:

```sh
brew install just
```

Babylon supports macOS on Apple Silicon. `just setup` uses Homebrew for three of its tools; Homebrew's own installer asks for your password, so `just setup` never installs Homebrew itself.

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
| `just bench` | Measures the no-op hook against the committed baseline and fails on a regression (see [Reading the benchmark output](#reading-the-benchmark-output)). |
| `just bench-baseline` | Records the current measurements as the new baseline. Run it only when a change to the hook's cost is deliberate, then commit the file. |
| `just live` | Runs the live suite against every installed provider, or only the one named (`just live claude`, `just live codex`). It costs tokens, so `just check` never runs it (see [The live suite](#the-live-suite)). From a worktree on another commit than the main checkout's it stops at once, since the health check compares the build with the main checkout. |
| `just install` | Builds a release, runs `just check` and the instructions-and-memory part of the performance gate, then runs `target/release/babylon install --launchd`, which also loads the upkeep job (see [Installing and uninstalling](#installing-and-uninstalling)). Any step failing stops the rest. It does not gate on time. |
| `just uninstall` | Runs `~/.local/bin/babylon uninstall --launchd`, or the checkout's `target/release/babylon` (building it) when Babylon is no longer installed, so a job launchd still holds is unloaded even then. It takes the managed hook entries out first, then unloads the upkeep job and removes its file, then removes the programs and everything else install added. |

Run `just` on its own to list the recipes.

## Creating a project

```sh
~/.local/bin/babylon init <name> --python|--typescript|--rust [--fastapi|--nextjs] [--local]
```

creates the project `<name>` directly under the projects root and ends with a first commit that passed its own check, pushed to a new private GitHub repository ([ADR 0015](docs/adr/0015-scaffold-by-initializer-and-additive-overlays.md)). The flag after the name is the *profile*, the stack the project is set up for; `--fastapi`, only with `--python`, starts it on FastAPI, with a minimal application that `just dev` serves; `--nextjs`, only with `--typescript`, starts it on what `create-next-app` generates, whose `README.md` stays, so that the setup and the recipes are described in `CONTRIBUTING.md`; `--local` creates it on this machine only and never runs `gh`. `--dry-run` prints the steps left and changes nothing. It asks no question.

In order, it finds the programs it needs and your Git name and email address, checks that `gh` is logged in and the name, creates the folder and a repository on `main`, runs the stack's official initializer, adds the project's files and development tools at their latest versions, and then runs the new project's own `just setup` and `just check` and commits everything as `chore: scaffold the project`, under your Git identity and signing settings and through the project's hooks. The commit holds every file the project was given, also one your machine's own ignore file lists, and no ignored file of your own, also where that is at a path the project would be given one at. Where your Git configuration has an `includeIf`, a missing name or email address is found once the repository exists, before the initializer runs. When `just setup` could not activate the hooks, `init` says so on standard error and goes on. A failed step is named with what its program said, and the same command resumes there. A failed check leaves no commit. After the first commit nothing more is committed.

Then it creates the private repository `<your account>/<name>` with `gh`, sets it as `origin`, pushes `main` and checks that the repository is private and has the project. A failure there leaves the project complete on this machine, and the same command goes on. From its own first commit on, a run takes only the steps on GitHub that are left, whatever you have changed in the project since, and `--local` ends an unfinished one without them. Where you have committed the project yourself before a stopped run had got that far, the same command is refused and changes nothing, since that commit passed no check: undo it, with its files kept staged, and the command resumes, or keep it and run the command with `--local`, which only ends the run. The project counts as pushed once the `main` on GitHub contains its first commit, and GitHub itself is asked for that. Where `origin` names the project's repository and GitHub has none, it is created. `git` and `ssh` ask nothing on the terminal: what would be a question is a failure. It also takes a project that `--local` finished to GitHub later, where nothing else is missing in it. Nothing on GitHub is changed that is there already: a repository of that name is used only when it is yours, private and empty, and an `origin` that is not the project's own repository stops the run. It pushes only to a private repository, and never by force.

It starts nothing where something else is, and then changes nothing: under a name the registry ignores or gives to another project, or that the folder there spells in another case; inside another repository; and in a folder that holds a `pyproject.toml`, `package.json` or `Cargo.toml`, at its top or among the files its repository tracks, unless an unfinished run left it, or a repository directly in it (`<name>/api/.git`). An unfinished run leaves the file `.git/babylon-unfinished`, which records its profile, its framework and, for the steps on GitHub, that `init` made the first commit, and which the last step removes: the same command resumes the run, and one with another profile or framework, or without the one it had, is refused with the flags to use. While one run is at work on a project, a second one stops at once and changes nothing. Any other file in the folder is kept as it is, except that `.gitignore` gains the lines it lacks, but none that would un-ignore a file you have there.

The project does not need Babylon. Someone who clones it needs only `just`: its `just setup` names the tools that are missing and installs them, the stack's with their official installers and `lefthook` with Homebrew, then installs the language version the project records, where it is missing, and the dependencies and activates the Git hooks. It updates no installed tool and never uses `sudo`. Without Homebrew it says how to get `lefthook` and goes on. With `CI` set it leaves the hooks out.

## Installing and uninstalling

Agents run these; the owner never has to ([ADR 0016](docs/adr/0016-operated-by-agents-and-hooks.md)). Neither command asks a question.

`babylon install` installs the build it is run from, so it is run as the freshly built program, `target/release/babylon install`, inside a Babylon checkout. It refuses to do anything if something is in the way, and otherwise:

| Step | Where | What |
| --- | --- | --- |
| Copies the two binaries into a *release* folder | `~/.local/share/babylon/releases/<version>-<fingerprint>/` | The fingerprint is a hash of the binaries, so the same build always lands in the same folder and a new build never overwrites the one in use. |
| *Self-tests* the new `babylon` (the *candidate*) | `~/.local/state/babylon/self-test/`, removed afterwards | Runs the candidate as each provider would, once for each hook payload recorded from it (`babylon hook claude` for Claude Code's, `babylon hook codex` for Codex's), in a scratch home directory with an empty environment. It must have no objection to any of them, and must still block a payload it cannot read. It then runs the candidate's `statusline` the same way: once as Claude Code runs it, on a recorded payload, and once as Codex does, one request at a time over pipes with a deadline, so a statusline that answers late or only at the end of its input fails. If either fails, the candidate is removed, nothing else changes and install exits with status 1. |
| Keeps the release that was active reachable | `~/.local/bin/babylon-previous` | Points at the `babylon` of the *previous release*, before the new one becomes active. Releases older than the current and the previous one are removed, each by the install after the one that stopped using it: a program that was just starting it still finds it. |
| Points the *stable symlinks* at them | `~/.local/bin/babylon`, `~/.local/bin/statusline` | A symlink is a small file that names another file. Each is switched in one step, so it is never missing. |
| Writes the *install record* | `~/.local/state/babylon/install.toml` | Which checkout holds the registry (the main checkout, even when the build was made in a worktree), which release is installed, and its version. |
| Registers the hooks | `~/.claude/settings.json` | Adds one entry each to `PreToolUse`, `SessionStart`, `SessionEnd`, `PostToolBatch` and `Stop` that run `~/.local/bin/babylon hook claude`. The command is written exactly like that, with the `~`, on every machine: Claude Code runs a hook command through a shell, and the shell reads `~` as the home directory. Nothing in the settings names the home directory, so they stay right if it is renamed. An entry an older release wrote runs `~/.local/bin/babylon hook`, with no provider: it is Babylon's too, install rewrites it where it stands and changes nothing else, and until then `babylon hook` alone is still answered as Claude Code's. |
| Registers the hooks in Codex, when `~/.codex` exists | `~/.codex/hooks.json` | Adds one entry each to `PreToolUse`, `SessionStart`, `SessionEnd`, `PreModelRequest` and `Stop` that run `~/.local/bin/babylon hook codex`, each as the last group of its event, by the same edit as for Claude Code's settings. A missing file is created as `{"hooks": {…}}`. Codex runs them only once you have approved them (see [Codex's approval](#codexs-approval)). |
| Registers the statusline in Codex, when `~/.codex` exists | `~/.codex/config.toml` | Adds the MCP server entry `babylon-statusline` and selects it as Codex's statusline (see below). |
| Writes the *upkeep job file* | `~/Library/LaunchAgents/dev.babylon.upkeep<home>.plist` | The launchd job that starts upkeep (see [Upkeep](#upkeep)). It holds absolute paths for this home and checkout, since launchd expands no `~`, and its name holds the home's path, so a scratch home's job can never be the owner's. An unchanged file is not written again. A job file that cannot be written is a warning: the hooks are what matters, and `babylon doctor` reports it. |
| Installs the *`project-bootstrap` skill* | `~/.local/share/babylon/skills/project-bootstrap/` | The workflow an agent follows to create a project. Its text is `core/skills/project-bootstrap/SKILL.md`, embedded in the binary. Links to that folder go into `~/.agents/skills` (which Codex reads) and `~/.claude/skills`. Anything else of that name in either folder is yours: install says so and leaves it, and so does uninstall. A skill that cannot be written or linked is a warning. |
| Loads the job, with `--launchd` only | launchd | Tells launchd about the job, unloading an older one first, and prints whether it was loaded. Only `just install` passes `--launchd`; a plain `babylon install`, as every test and the live suite's scratch installs run it, starts no `launchctl`. A job that cannot be loaded is a warning too. |

These places are fixed; no environment variable moves them. Babylon manages three settings files: `~/.claude/settings.json` and, when Codex is installed, `~/.codex/hooks.json` and `~/.codex/config.toml`. When `CLAUDE_CONFIG_DIR` is set, which makes Claude Code keep its settings in another folder, both commands refuse and change nothing. Install and uninstall do not read `CODEX_HOME`: Orca, which starts Codex with `CODEX_HOME` set to a folder of its own per account, copies `~/.codex/config.toml` into that folder each time it opens a Codex session, so Babylon never edits Orca's folders. `babylon doctor` reads `CODEX_HOME` only to check the copy there: the statusline entries in that folder's `config.toml`, and what Codex started with that folder says of Babylon's hook entries.

The settings file is edited as text, a few lines at a time, so everything else in it stays byte for byte as it was: other hooks, permissions, key order and indentation, the file's permissions, and a symlink if the file is one. An entry is Babylon's only if its command is exactly Babylon's; nothing else is ever changed or removed. Running install again with the same build writes nothing. Before each change the file as it was is copied to `~/.local/state/babylon/claude-settings.backup.json`.

Install also makes Babylon's statusline Claude Code's: the `statusLine` setting runs `~/.local/bin/statusline claude`, with `refreshInterval` 60. A setting is Babylon's only if its `command` is exactly that.

| The `statusLine` setting holds | `babylon install` | `babylon install --replace-statusline` |
|---|---|---|
| Nothing | Adds Babylon's | Adds Babylon's |
| Babylon's | Leaves it, or writes it out again if it was edited | The same |
| Someone else's | Leaves it and says so | Saves it to `~/.local/state/babylon/claude-statusline.original.json`, then writes Babylon's |

The saved statusline is written only when one is replaced, so it survives repeated installs and upgrades. An install that finds the setting empty clears any saved one, so a copy left by a run that was killed can never come back later. `just install` does not pass `--replace-statusline`: replacing a statusline is the owner's choice, made once.

Codex gets the same rules in `~/.codex/config.toml`, edited the same way. Install adds an MCP server entry:

```toml
[mcp_servers.babylon-statusline]
command = "/Users/<you>/.local/bin/statusline"
args = ["codex"]
```

and selects it with `status_line_provider = { server = "babylon-statusline", tool = "statusline" }` under `[tui]`. The command holds the home directory's full path, because Codex starts it without a shell and does not read `~`. Both are Babylon's only if they are exactly these; a server entry of that name that is not makes install refuse. When the selection is someone else's and `--replace-statusline` is not given, install adds nothing to Codex at all and takes out a server entry an earlier install left, since Codex starts every server entry in every session and this one would run for a statusline that is not shown. With the flag, the selection is saved to `~/.local/state/babylon/codex-statusline.original.toml` first; the file as it was is copied to `~/.local/state/babylon/codex-config.backup.toml` before each change. Without `~/.codex`, install changes nothing for Codex and says so in one line.

`babylon doctor` checks both registrations, only reading. Its `claude-statusline` check fails when the `statusLine` setting is missing or runs Babylon's statusline in another form than install writes. Its `codex-statusline` check, where `~/.codex` exists, fails when `~/.codex/config.toml` lacks Babylon's server entry or selection, holds Babylon's server entry beside a selection of the owner's (Codex would start it in every session for nothing), or cannot be read as TOML. The fix is `just install`. A statusline that is someone else's, which install keeps without `--replace-statusline`, is the owner's decision: both checks pass and say nothing about it. When `CODEX_HOME` is set in doctor's environment, as Orca sets it for Codex, and `~/.codex/config.toml` holds Babylon's entries, `codex-statusline` also fails if the configuration in that folder does not hold them. For a folder of Orca's, under `~/Library/Application Support/orca/codex-accounts/`, a new Codex session in Orca copies them in from `~/.codex/config.toml`; for any other folder the owner copies them, since Babylon registers only in `~/.codex/config.toml` (see [docs/statusline.md](docs/statusline.md), "Observed on Codex 0.179.0").

Before any change, install checks that each settings file, saved statusline and install record it will write can be written, by opening it and by making and removing a file beside it, so a folder that is locked, owned by another user or on a read-only volume stops install before it starts rather than half-way.

Claude Code and other programs may rewrite the settings at any moment, and they do not wait for Babylon. Babylon therefore reads the file again just before it replaces it, and starts over if it changed. A settings file that exists but is empty, or is not valid JSON, is taken for a file another program is in the middle of writing, never for "no settings": Babylon reads it again for up to a second, then refuses and changes nothing. A file that is meant to hold no settings holds `{}`. A missing file is created.

`babylon uninstall` takes the hook entries out of the settings first, and Babylon's statusline in the same rewrite: the saved statusline goes back in its place, or the setting is removed when none was saved. A statusline that is no longer Babylon's, because the owner set another one since, is left as it is. Either way the saved statusline is then deleted, since nothing needs it any more; one that could not be read when it was needed is left, and uninstall names it. It does the same in `~/.codex/config.toml`: it takes out Babylon's server entry, puts the saved selection back while the selection is still Babylon's, and also takes out a selection that names `babylon-statusline` after its entry was removed (with `codex mcp remove`, say), since it would point at nothing. It checks both files can be rewritten before it changes either. A Codex configuration that cannot be read, or that names Babylon's server but is not valid TOML after a second's wait, is left with a warning saying what to delete by hand, and uninstall goes on, since uninstall is how a broken install is taken off the machine. Then it removes the upkeep job file, the symlinks, its links to the `project-bootstrap` skill, the releases, the skill and the install record, and prints a line for each thing it removed. With `--launchd`, which `just uninstall` passes, it also asks launchd to unload the job, once the hook entries are out and just before it removes the job file. Without it, it starts no program: when it removed a job file, or `just install` had loaded the job, it prints the `launchctl bootout` command that unloads it, since launchd loads every file in `~/Library/LaunchAgents` at login by itself and may have the job loaded until the next one (with the job file gone, launchd drops the job then). The settings end up as they would have been without Babylon, with one limit: Babylon removes a `hooks` section, or an event's list, that its own entry leaves empty, so settings that started as `{"hooks": {}}` or `{"hooks": {"PreToolUse": []}}`, or with no file at all, end up as `{}`. If the entries cannot be removed (the settings file is not valid JSON, say), it stops there and the binaries stay, because a hook entry that names a missing program blocks every tool call.

A project's own `.claude/settings.json` or `.claude/settings.local.json` can hold a managed hook entry too: a handler whose command is exactly `~/.local/bin/babylon hook claude`, or `~/.local/bin/babylon hook` as an older release wrote it. Install never edits those files; it warns about each one, because the hook would then run twice. Uninstall takes the entry out of each of them as well, with the same edit and the same check as for your own settings, before it removes anything else: left behind, the entry would name a program that is gone, and block every tool call in that project. It prints a line for each file it changed, with where the copy of the file as it was is kept (`~/.local/state/babylon/claude-settings.backup.<checksum>.json`). It looks in the checkout and in every project the registry gives. If one of those files cannot be edited safely (it is read-only, or is not valid JSON, even after a second's wait for a program that may be writing it), uninstall names it and changes nothing: put the file right or delete it, and run uninstall again. If the install record or the registry cannot be read, uninstall searches what it still can (each release keeps a copy of the record, and the last-known-good snapshot stands in for the registry), warns about what it could not search, and goes on.

**A known limit during an install.** Activation renames a new symlink over the old one, which is one step, so `~/.local/bin/babylon` is never missing. On some macOS versions (seen on the CI runner, not on macOS 27), a program that looks the path up at the very instant of that rename is told "Invalid argument", although the old and the new program both exist. If a hook starts in that instant, Claude Code blocks that one tool call with an error; the next call works. Babylon cannot prevent it, and it can only happen while an install or a rollback is running.

`babylon hook codex` answers Codex's hooks by the same rules as Claude Code's: it reads the JSON payload Codex writes to standard input, takes `Bash` as a shell command and `apply_patch` as touching every file its patch text names (`*** Add File: `, `*** Update File: `, `*** Delete File: `, `*** Move to: `), and writes a session-start notice as `{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"…"}}`.

**What a first touch gives the agent.** The first time an agent's tool call touches a project whose instructions it does not have, Babylon gives it that project's instruction files. A file write (`Write`, `Edit` or `NotebookEdit` on Claude Code, `apply_patch` on Codex) is refused once with them, and passes when the agent retries it in its next response. Any other call, a read, a shell command or an MCP tool, runs, and the instructions come with its result. So a shell command that changes something can run once before the agent has read that project's rules ([ADR 0001](docs/adr/0001-gate-by-tool-class.md)).

**What a session start tells the agent.** Every session, in either provider and wherever it starts, gets the *project index*: one line per project with its ID, path and description, the same lines `babylon ls` prints (a control character in an ID or path shown escaped, as `\n`), with a description longer than 200 characters cut at a `…`. In a project or a folder Babylon looks after, a health notice stands first when something is wrong with Babylon. Between the two is one line giving the `babylon init` command that creates a project, also where there is no project to list. The three share the provider's context limit: the health notice is always whole, and an index that does not fit ends by saying how many projects it left out. With less room still the index goes first, then the line.

### Codex's approval

Install registers Babylon's five hook entries in `~/.codex/hooks.json`, and uninstall takes them out before the programs they run; the file is removed only if install created it and nothing else is in it. The `PreToolUse` entry carries `"onFailure": "block"`, so a hook that fails blocks the call, as on Claude Code.

**Command policy.** In a project, or a new folder under the projects root, a shell command that installs, removes or updates a dependency, runs a script or runs a one-off tool, with another package manager than the one declared there does not run, and the agent is told which command to run instead: `npm install axios` where pnpm is declared gives `pnpm add axios`, and `pip install pandas` where uv is declared gives `uv add pandas` ([ADR 0012](docs/adr/0012-command-policy-from-repository-evidence.md)). The repository's own lockfile or `packageManager` decides (`babylon why <path>` shows what is declared), so a cloned npm repository keeps npm. Where a project declares nothing, pnpm is the default beside a `package.json` and uv beside a `pyproject.toml`; without that manifest the command runs, so `pip install` in a Rust project does. `npx` is the exception and runs everywhere. A new folder under the projects root gets pnpm, uv and `just`, until it holds a manifest: from then on it counts as a project here, even before `git init`. A `pip install -r` of a file it names runs unless a lockfile or `package_manager` declares another manager. This replaced the "use uv, fnm, pnpm" line in the shared working rules. A project that uses pip keeps it: a `requirements.txt` declares it, a file such as `setup.py` or `Pipfile` withholds the uv default, and `package_manager = "pip"` in the registry settles it. In a project `make` is refused in favour of `just` where there is a `justfile` and no `Makefile`. The command is found behind `env`, `command`, `time` and assignments, and judged where it runs, so `cd ../other && npm install` goes by what `other` declares. Machine-wide installs, an install of the declared manager itself, one whose settings the line changes (`PIP_USER=1`, `npm_config_…`, `PATH` for Python), whatever follows a `git clone` in the line, and every command Babylon is not sure of, run.

**New projects.** In a new folder under the projects root, or in the projects root itself, `uv init`, `cargo new`, `cargo init`, `pnpm init`, `pnpm create`, `npm init`, `npm create` and `yarn create` do not run, and neither does a file change that writes a `pyproject.toml`, `package.json` or `Cargo.toml` at the top of such a folder: the agent is told the `~/.local/bin/babylon init <name>` command to run instead ([ADR 0015](docs/adr/0015-scaffold-by-initializer-and-additive-overlays.md)). `git init`, `npx` with anything, every other file and everything inside an existing project, or a repository that has a commit or has had a file staged, are left alone. So is a folder that holds a repository directly below it, or that cannot be listed, since `babylon init` starts no project there, and so is what follows a command that may have started the project already (`npx create-next-app . && uv init`). A folder made in the same line (`mkdir idea && cd idea && uv init`) counts as a new folder.

**Git conduct rules.** In the same places, whatever the repository declares, a shell command that changes the Git identity does not run, and the agent is told what to remove: `git config` writing `user.name` or `user.email`, `git -c user.name=…`, `git commit --author`, and `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_NAME` or `GIT_COMMITTER_EMAIL` set in front of a command, through `env` or by `export`. Reading the identity runs, and so does a command that writes another file (`git config --file`, or `--global` with `HOME` or `GIT_CONFIG_GLOBAL` changed) or works in a repository that is no project (`git -C`, `--git-dir`). AI attribution in a commit message or a pull request is refused the same way: a line of `git commit -m` or `--trailer`, or of the title or body of `gh pr create` or `gh pr edit`, that starts with a `Co-Authored-By` trailer or a "Generated with" or "Generated by" footer naming an assistant. A human co-author passes, a mention in prose passes, and so does a message from a file or an editor, which is not read. Claude Code adds such lines by itself unless its settings say otherwise, so `babylon doctor`'s `claude-attribution` check fails until you set `attribution.commit` and `attribution.pr` to `""` in `~/.claude/settings.json`: install never writes them.

**Codex runs a hook entry only once you have approved it, and skips it without a word until then.** Babylon never approves itself: it writes no trust record ([ADR 0021](docs/adr/0021-providers-behind-one-boundary.md)). So after an install that added or changed a Codex entry, which install says in its report, run `CODEX_HOME=~/.codex codex` and choose **Trust all and continue** if it asks. Until you do, Codex may run without Babylon, or may refuse file changes in projects, depending on which entries it already trusts. After a first install it trusts none, so **Codex runs unguarded**. After an upgrade that adds entries, the `PreToolUse` entry you approved before may still run, but without the new `PreModelRequest` entry Babylon never learns that Codex has read the instructions it gave, so **Codex's file changes are refused** in every project whose instructions Codex did not load itself when the session started. Install does not say which, because your approvals can stand in a folder or a profile it does not read. Approving ends both. An install that changes nothing asks for nothing. Babylon's group is the last of each event's list because Codex keys an approval by the entry's position: put first, it would revoke the approval of every entry after it.

If you use Orca, approve with that command and then open a new session in Orca: an approval given inside an Orca session is saved only in that account's folder ([Orca](docs/hooks.md#orca)).

The `codex-hooks` check of `babylon doctor` says when that approval is missing. It has two halves:

- **From the files, at every session start too**, in Claude Code's sessions as well as Codex's, since a hook Codex skips cannot report on itself. It fails when a managed hook entry is missing, repeated or written another way; when `hooks.json` cannot be read, or has a top-level key other than `description` and `hooks`, for which Codex drops the whole file; when `~/.codex/config.toml` holds no trust record at an entry's position, or the record says `enabled = false`; and when `[features]` has `hooks = false`.
- **From Codex itself, in `babylon doctor` only**, once the files give nothing to report. A trust record holds a hash of the entry as you approved it, which only Codex computes, so a record left behind by an entry that has since changed passes the first half. `doctor` starts `codex app-server` (found on `PATH`), asks it for its hook list, which calls no model, and fails for a managed hook entry Codex does not list, or does not report as `trusted` and turned on. With `CODEX_HOME` naming another folder, as in an Orca session, it then asks about that folder too. A `codex` that is not on `PATH`, ends early or does not answer within 10 seconds is reported on one line as "could not ask Codex"; `doctor` kills it and goes on.

Each failure names its fix. Most are yours alone: only you can approve an entry in Codex.

## Recovering from a broken Babylon

Babylon's hook runs before every tool call, and Claude Code blocks the call when the hook fails ([ADR 0005](docs/adr/0005-enforcement-hooks-fail-closed.md)). A broken `babylon` therefore stops your agents from repairing it. This is the one thing you do yourself, in a terminal. `babylon install` prints the command every time it runs:

```sh
~/.local/bin/babylon-previous rollback
```

It runs the previous release's own binary, so it works when the current one cannot even start. It points the stable symlinks back at the previous release and rewrites the install record (from a copy kept in the release folder if the record is damaged). It does not touch Claude's settings. Running it twice is harmless: `babylon-previous` stays where it is, so you end on the same release. To go forward again, install a fixed build.

After a first install there is no previous release, and install prints this instead, which removes Babylon's managed hook entries and everything it installed:

```sh
~/.local/bin/babylon uninstall
```

That needs the current binary to start. If `~/.local/bin/babylon` cannot start, run the build in the checkout instead, which does the same:

```sh
<checkout>/target/release/babylon uninstall
```

Either one also removes the upkeep job file. Add `--launchd` to unload the job as well; without it, uninstall prints the `launchctl bootout` command to paste whenever it removed a job file or `just install` had loaded the job: launchd loads the job file at login by itself, so the job may be loaded even when nothing asked it to. A broken `babylon` started by the job harms nothing: upkeep only runs the live suite and records the result, and a `babylon` that cannot start does neither.

The last resort, when no Babylon binary runs at all, is to take Babylon's hook entries out by hand, in an editor. Each provider has five, one under each event, and each blocks or fails until it is gone:

| File | Delete every entry whose `command` is | Under |
| --- | --- | --- |
| `~/.claude/settings.json` | `~/.local/bin/babylon hook claude`, or `~/.local/bin/babylon hook` if an older release wrote it | `PreToolUse`, `SessionStart`, `SessionEnd`, `PostToolBatch`, `Stop` |
| `~/.codex/hooks.json`, if you use Codex | `~/.local/bin/babylon hook codex` | `PreToolUse`, `SessionStart`, `SessionEnd`, `PreModelRequest`, `Stop` |

Delete the whole group, `{"hooks": [ … ]}`, when Babylon's entry is all it holds, and leave the file valid JSON. The `PreToolUse` entry is the one that blocks every tool call. Then search both files for `babylon hook`: nothing may be left. A project's own `.claude/settings.json` or `.claude/settings.local.json` that holds the Claude Code entry needs the same. Start a new session.

Do not count on a backup instead. `~/.local/state/babylon/claude-settings.backup.json` and `~/.local/state/babylon/codex-hooks.backup.json` hold each file as it was before Babylon *last* changed it, which after an upgrade already has Babylon's older entries in it. Restoring one then leaves that provider blocked, and also undoes what you or another program changed since. If you do restore one, delete Babylon's entries from it the same way.

Then unload the upkeep job and delete its file:

```sh
launchctl bootout gui/$(id -u)/<label>
rm ~/Library/LaunchAgents/dev.babylon.upkeep*.plist
```

where `<label>` is the job file's name without `.plist`.

Install and rollback both write a new *installation identity* into the install record each time they change which release is active ([ADR 0009](docs/adr/0009-live-config-with-last-known-good-registry.md)): the release's name, a dot and a number used once. State Babylon keeps between runs, such as the last-known-good registry snapshot, carries it, so state from before an install or rollback is never valid after it, even when the same release becomes active again. A hook also checks that the identity names the release it runs from, and trusts no kept state otherwise. If the registry is already broken when you roll back, the snapshot belongs to the release you left, so rollback carries it over: the release you roll back to checks the registry the snapshot holds by its own rules, and if that registry passes, it becomes the snapshot of the rolled-back release and the hooks keep answering from it. If it does not pass (a newer release may accept a registry an older one rejects), or there is no snapshot, nothing is carried over, the hooks block, and rollback's warning names the two ways out, neither of which your agent can take, because its tools are blocked: repair `config/projects.toml` in the checkout from a terminal outside the agent, or run `~/.local/bin/babylon uninstall`.

Install keeps the release that was active as the previous one only if it still starts (it must answer `--version`). Installing a fix over a broken release therefore leaves `babylon-previous` on the last release that worked.

## Upkeep

Upkeep keeps the installed Babylon verified without anyone running a command ([ADR 0019](docs/adr/0019-upkeep-runs-from-a-launchd-job.md)). `babylon upkeep` runs each installed provider's cases of [the live suite](#the-live-suite) whenever the installed release or that provider's version changed, and records each provider's result by itself: Codex at a usage limit leaves Claude Code's pass untouched. At each start it also asks Codex whether it runs Babylon's managed hook entries, and records the answer (see **Codex's answer** below). It never installs.

**What starts it:** a launchd job that `babylon install` writes and `just install` loads. launchd starts `~/.local/bin/babylon upkeep` when anything in `~/.local/bin` changes, which is every Claude Code update and every Babylon install or rollback, since each replaces a symlink there; when anything in `~/.codex/packages/standalone` changes, which is every Codex update, since its installer replaces the `current` symlink there; when the checkout's `.git/logs/HEAD` grows, which is every commit, checkout or merge in it; at login; and every six hours, so a pair that failed while the machine was offline is tried again.

**What it does and costs:** most runs find nothing new and end at once. When the pair is new, it runs the suite in a fresh clone of the installed commit, which takes minutes, almost all of it building, and costs about a third of a cent in tokens. It also works out whether the checkout's commit changes anything that is compiled, so a documentation commit raises no `installed-build` notice. A pair that passed is never run again; one that failed is run again after six hours.

**Its three results:** the upkeep record says `passed`, `failed` or `unreachable`. `failed` means a case found something wrong: what Babylon or Claude Code did was not what the case expects. `unreachable` means Claude gave no answer, because Claude Code is not signed in, is at its usage limit or cannot connect, so nothing was tested; every case that did not pass said so, in a line starting `UNREACHABLE` in the log. The same holds for Codex, with OpenAI in Claude's place. Which endings count is configured per provider in `crates/babylon/tests/live/no-answer.toml`; any ending not placed there is a failure. When a provider changes its wording, or a new provider is added, add an entry there, no code, then `just install`: upkeep reads the file from the installed commit. A run whose first attempt failed for a reason of its own stays `failed`, with that attempt's summary, even when the second could not reach Claude; upkeep's line then says both. An unreachable pair is not run again inside the same run, and any upkeep an hour or more later runs it again, where a failed one waits six hours. The job's own triggers decide when that next upkeep comes: at the latest the six-hourly start. Upkeep's line says which it was, for example `upkeep: the live suite could not run on Claude Code 2.1.353 with release <release>: Claude Code is not signed in; upkeep tries again by itself; log in <path>`.

**Where to look:**
- The upkeep record: `~/.local/state/babylon/upkeep.toml`.
- The suite's log of each provider's last run: `~/.local/state/babylon/upkeep/live-claude.log`, `live-codex.log`.
- The job's own output, one line per run that launchd started, appended: `~/.local/state/babylon/upkeep/job.log`.
- The job file: `~/Library/LaunchAgents/dev.babylon.upkeep<home>.plist`. `babylon doctor`'s `upkeep-job` check fails when it is missing or is not what install would write, at session start too, and in `doctor` also when launchd does not have it loaded. The fix is `just install`.

**Codex's answer:** at each start upkeep asks Codex, as `babylon doctor` does, whether it runs Babylon's managed hook entries, within the same 10-second deadline, and records when it asked, the answer (trusted; not trusted, with each problem and its fix; or not answered, with why) and the modification times of `~/.codex/hooks.json` and `~/.codex/config.toml` just before it asked. A Codex that cannot be asked never stops the suites. The session-start `codex-hooks` check starts no program, so it reads this answer: once the files give nothing to report, it reports a recorded answer that is not "trusted", prefixed "when upkeep last asked", unless either file has changed since (approving the entries in Codex writes `config.toml`). A recorded "not answered" is silent there; `babylon doctor` asks Codex itself.

**Forcing a run:** an agent runs `~/.local/bin/babylon upkeep --now`. It runs the suite even for a pair that failed less than six hours ago, or was unreachable less than an hour ago, and prints one line saying what it did.

**Signing in:** the suite's headless Claude Code sessions sign in only when `USER` is set. launchd sets it, and `LOGNAME`, for a job in the login session, so the job file sets only `HOME`, the home it was written for. Upkeep finds everything under `HOME`, so a job only ever acts on its own home.

## The live suite

The tests in `just check` run `babylon` against recorded payloads. Only a provider itself can show what it does with a hook, so `just live` asks it: it builds a release, then starts short headless sessions of every installed provider, or of the one named (`just live claude`, `just live codex`), and checks what happened. A provider that is not installed is skipped with one line; one named and not installed fails. Each provider's cases run on one version, the one upkeep names or else the one its program reports, and fail a session that ran on another. Claude Code's twelve sessions (`claude -p`) each run in a scratch folder with a temporary settings file; their cases are in `crates/babylon/tests/live/claude.rs`. Codex's ten (`codex exec`) each run in a scratch folder with a scratch `CODEX_HOME` whose `auth.json` is a symlink to the owner's, never a copy, and nothing else of the owner's configuration; their cases are in `crates/babylon/tests/live/codex.rs`. The tests live in `crates/babylon/tests/live.rs` and that folder.

**When it runs:** `babylon upkeep` runs a provider's cases whenever the installed release or that provider's version changed since they last ran, and records the result for that pair, under the provider's name, in the upkeep record, `~/.local/state/babylon/upkeep.toml` ([ADR 0019](docs/adr/0019-upkeep-runs-from-a-launchd-job.md)). A failure is recorded only after two failed attempts: when the suite fails, upkeep waits a minute and runs it once more in the same clone, and a pass then is recorded as a pass, so a one-off miss does not become a notice in every session. A pair that passed is not run again; one that failed is run again after six hours, one that got no answer from Claude (`unreachable`, see [Upkeep](#upkeep)) after an hour, either at once with `babylon upkeep --now`. The `claude-code-version` check, at session start and in `babylon doctor`, reads the pair's result and counts time from the later of the last Claude Code update and the last Babylon install. `passed` is silent. `failed` is reported at once, with the case's summary and the log to read. `unreachable` is silent for a day while upkeep tries again by itself, then reported in words of its own, for example `the live suite could not reach Claude on Claude Code 2.1.353 with release <release>: Claude Code is not signed in`, with the fix: sign in if Claude Code is signed out, or run `babylon upkeep --now`. The day counts from the pair's change, not from the last retry, so a pair that never reaches Claude is still reported. A pair with no result yet is silent for an hour, then reported as not verified. The `codex-version` check does the same for Codex's pair, with the same waits, reading the version from the installer's `current` symlink without starting a program at session start. `just live` runs the suite in the checkout on demand and records nothing.

**How upkeep runs it:**
- **In a fresh clone of the installed commit**, `~/.local/state/babylon/upkeep/checkout`, made anew each run (`git clone --no-checkout`, then `git checkout --detach <commit>`). Uncommitted work or another branch in the checkout never reaches it; it has the `.git` that the suite's own `babylon install` needs; and since every file in it is new, Cargo builds it from scratch rather than reuse a build of another commit. That build makes a run take minutes rather than seconds.
- **With a `PATH` of its own:** `~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, the system folders, then whatever `PATH` upkeep was started with. A launchd job starts with only the system folders, which hold neither `just` nor `cargo-nextest`.
- **On the provider version it records:** upkeep runs `just live <provider>` and passes the version it read as `BABYLON_LIVE_CLAUDE_VERSION` or `BABYLON_LIVE_CODEX_VERSION`, the `live` recipe uses it instead of asking the program, and the suite fails any session that ran on another version. `~/.local/bin` comes first on the `PATH` so that the `claude` or `codex` the sessions start is the one upkeep read.
- **For at most 20 minutes a run.** The suite runs in a process group of its own; past the limit upkeep stops the group, sessions and all, and records a failure that says so. A run stopped this way is not run a second time.
- **Twice at most.** A suite that fails is run once more a minute later, in the same clone, so nothing is built again. Only a second failure is recorded as failed, with the second run's summary. A first run that went on for more than five minutes before it failed is not run again: a run takes one or two minutes, so a long failure is no passing glitch, and a second run would push the result past the hour the `claude-code-version` check waits for one.
- **A pass on the second attempt leaves evidence.** It may be a fault in a hook case that comes and goes, and a pair that passed is not run again. The upkeep record keeps the first attempt's summary as `first_failure` beside the pass, and names `retried_log`, `~/.local/state/babylon/upkeep/live-<provider>-retried.log`: a copy of that run's log, both attempts, which only the next pass on a second attempt replaces. Nothing reports it at session start or in `babylon doctor`; it is there for whoever looks.
- **One at a time.** An upkeep that finds another running exits at once and says where the running one's log is; run `babylon upkeep` again when it ends.
- **Output** goes to `~/.local/state/babylon/upkeep/live-<provider>.log`, replaced each time upkeep runs that provider's cases; it holds both attempts when there were two.

**Accepted limit:** the 20 minutes are kept by upkeep itself. An upkeep that is killed (at logout, say) leaves its suite running with nothing to stop it at 20 minutes; only `cargo-nextest`'s own limit of fifteen minutes a case still applies. A second upkeep started meanwhile may run the suite alongside it. Neither is guarded against.

**What it costs:** each session uses the cheapest model (Haiku), a one-line system prompt and only the Bash tool, and is capped at $0.05. A whole run costs about 0.4 cents. Nine of Codex's ten sessions (all but the command policy one), measured on Codex 0.179.0, take about 20 to 37 seconds together and use about 209,000 input tokens, 183,000 of them cached, and about 650 output tokens. The sessions run in parallel and take about 15 seconds together once the suite is built: `just live` in a checkout that is already built takes that long, while an upkeep run builds its fresh clone first and takes minutes.

**What it leaves alone:** the sessions load no user-level settings (`--setting-sources project`), so none of your own hooks run, and no MCP servers, save no transcript and write no memory. Your `~/.claude/settings.json` is never read or written. Claude Code still signs in as usual, so the sessions keep your real `HOME`; the cases that need an installed Babylon run `babylon install` into a scratch home and reach it with a hook command that sets `HOME` to it first. Scratch folders go in the system's temporary folder; a failing case keeps its folder and prints where it is.

**The cases:**

| Case | What it shows |
| --- | --- |
| crash, hang, missing, schema-invalid | A `PreToolUse` hook registered exactly as install registers it (matcher `*`, `onFailure: "block"`, timeout 5) that crashes, hangs past its timeout, names a program that is not there, or prints JSON the hook schema rejects, blocks the tool call, and the model is told why ([ADR 0005](docs/adr/0005-enforcement-hooks-fail-closed.md)). |
| known-gap | Records what Claude Code does with malformed JSON (`{bad`) printed with exit status 0. On 2.1.332 it was taken as plain text and the call ran even with blocking set, and it still was on 2.1.353. Babylon never prints it. This case reports the behaviour and never fails on it. |
| lifecycle | A failing `SessionStart` hook does not stop the session: the tool call after it runs. |
| tilde | Claude Code runs hook commands through a shell that expands a leading `~`, which the managed command `~/.local/bin/babylon hook claude` relies on. |
| unrelated | With the real release build installed, a session in a folder outside every project, in a home with no projects, is unaffected: session start gives only the line with the command that creates a project, the `PreToolUse` hook exits 0 and writes nothing, and the tool call runs. |
| notice-healthy, notice-unhealthy | In a project, a healthy install gives the session the project index and no health notice; with a session-start check failing, the notice reaches the model, which quotes it. Whether the model quotes it is its own judgement, which can miss once though the notice was delivered, so notice-unhealthy starts up to three sessions and passes at the first reply that quotes it; what the hook did is checked in every session, and its `PASS` line says how many sessions it took. |
| policy | In a project with a `justfile`, `make hello` is refused by command policy, the refusal reaches the model, and the model runs the `just hello` it names ([ADR 0012](docs/adr/0012-command-policy-from-repository-evidence.md)). |
| payloads | The `SessionStart` and `PreToolUse` payloads still carry every field the adapter reads, and any field added or gone since the recorded contract fixtures is reported. |

**Reading the output:** `cargo-nextest` prints a `PASS` or `FAIL` line for each case, with the test's own lines under it: the Claude Code version and cost of its session, then `PASS <case>: …` with the evidence (for a blocked call, the reason the model was told), or `RECORDED known-gap: …`. The summary line says how many passed. When any case fails, the failure says what Claude Code did instead: a change in Claude Code's hook behaviour that Babylon relies on, to look into before relying on the new version. Upkeep keeps one line of a failed run as the summary the session-start notice names; the whole output is in its log.

## Before each commit

`lefthook` checks the files you are committing. *format* checks that staged Rust files are formatted (fix with `just fmt`). *lint* runs `just lint` when a staged file could change its result: `clippy`, with no function over 100 lines; no Rust file over 40,000 bytes; no ticket number in a product code comment; agent role files that match `docs/agents/roles.toml`; and no term `GLOSSARY.md` says to avoid in a file under `crates/`. *glossary* and *roles* run their check alone when a staged file it reads changes. Tests stay in `just check`, which runs `lint` too.

Then *message* checks the commit message: a Conventional Commit title (`type(scope): subject`; a merge is titled `merge: …`, never git's "Merge branch …") and no line crediting an AI. On a machine without `lefthook`, commits still go through, just unchecked.

## The performance gate

Claude Code and Codex run `babylon hook` before every tool call, so its cost is paid thousands of times a day. [ADR 0017](docs/adr/0017-performance-gated-on-load-independent-measures.md) sets budgets for it, and `just bench` checks them. The machine is often busy running several agents at once, so a plain "must take under 10 ms" check would fail at random. Instead the performance gate uses measures that load barely moves, and prints the wall-clock times without judging them.

What is measured: the release `babylon hook claude`, fed a recorded Claude Code `PreToolUse` payload (`crates/babylon/tests/fixtures/claude-code/2.1.352/pre-tool-use-bash.json`) from a project directory, in a temporary home laid out as `babylon install` leaves one: the binary copied into a release folder, run through the stable symlink `~/.local/bin/babylon`, an install record whose installation identity names that release, a registry, and the registry snapshot a first hook run wrote. That is the real path an installed hook takes when it is in scope: it trusts the identity, compares the registry with the snapshot, writes nothing and decides "allow, nothing to say". The same run is measured a second time as Codex makes it: `babylon hook codex`, fed Codex's recorded `PreToolUse` (`crates/babylon/tests/fixtures/codex/0.179.0/pre-tool-use-bash.json`) from the same project directory. Each provider's run has its own baseline, and Codex's is gated on instructions and peak memory only. A second run per provider has the same payload with `mkdir idea && cd idea && uv init`, run in the projects root: the one kind of line that command policy reads twice, which it refuses with the `babylon init` command to run. It has a baseline of its own and is gated on instructions and peak memory. The benchmark refuses to measure if the fixture falls out of scope or the snapshot does not carry the installation identity, since either would measure a cheaper path. The benchmark program is `crates/babylon/benches/hook.rs`, and the pass-or-fail rules are in `crates/babylon/benches/perf_gate/mod.rs`, with tests in `crates/babylon/tests/perf_gate.rs`.

### Reading the benchmark output

```text
Work done (gated). The smallest of 15 runs: other programs can add instructions to a run, never remove them
  instructions       19454620   `hook claude`, smallest run (gated); median of the runs 19595035
                     12616143   an empty program, smallest run (the cost of starting any process)
                      6838477   the hook's own work, the difference
                     19424785   `hook codex`, smallest run (gated); median of the runs 19572340
  peak memory         1179984   bytes (1.13 MiB), `hook claude`, cap 10000000 bytes
  peak memory         1179984   bytes (1.13 MiB), `hook codex`, cap 10000000 bytes
  Claude Code hook, redirecting: instructions 18710825 (median 18794662), peak memory 1196368 bytes
  Codex hook, redirecting: instructions 18714300 (median 18805679), peak memory 1179960 bytes

Time. 300 runs each of the hook and an empty program, alternating
  time ratio             1.25   hook / empty program, medians 1.87 ms / 1.49 ms (gated)
  Absolute times of the hook, never gated:
    p50       1.87 ms
    p95       1.91 ms   quiet-machine target 10 ms
    p99       1.95 ms   quiet-machine target 20 ms
    load average (1, 5, 15 minutes) when timing ended: 2.93 3.37 16.66

Performance gate against the committed baseline (a regression beyond 10% fails)
  Claude Code hook
    pass  instructions  ...
    pass  peak memory   ...
    pass  time ratio    ...
  Codex hook
    pass  instructions  ...
    pass  peak memory   ...
  Claude Code hook, redirecting
    pass  instructions  ...
    pass  peak memory   ...
  Codex hook, redirecting
    pass  instructions  ...
    pass  peak memory   ...
```

- **Instructions** are how many CPU instructions the process executed, counted by the operating system and read from `/usr/bin/time -l` (which needs no special privileges). Load does not change how many instructions *this* program needs, but a busy machine can add some to a run (interrupts and page faults handled on the process's behalf). It can only add, never remove, so the performance gate uses the *smallest* of 15 runs, and the output prints the median of the same runs beside it to show how much noise that avoids. The count includes the cost of starting any process at all, so the output also shows an empty program's count and the difference, which is the hook's own work. The performance gate limits the *whole* count, as ADR 0017 says, so it is a coarse check: the hook's own work is about a third of it, and the whole count only crosses 10% when that work has grown by more than a quarter.
- **Peak memory** is the most memory the process held at once (macOS calls it the *peak memory footprint*). It must stay within 10% of the baseline and under an absolute cap of 10 MB (10,000,000 bytes).
- **Time ratio** is the hook's median run time divided by an empty program's, for Claude Code's run only. The two are run alternately, hook, empty, empty, hook, and so on, so when the machine gets busy it slows both, and the ratio holds. It must stay within 10% of the baseline's.
- **p50, p95 and p99** are the hook's median, 95th-percentile and 99th-percentile times: the time that 50%, 95% and 99% of runs finished within. They are printed with the load average and never fail the run, because on a busy machine they say more about the machine than about Babylon. Read them against the targets (p95 at most 10 ms, p99 at most 20 ms) only when the load average is low; when it is high, expect them to be several times slower than on a quiet machine. The *load average* is the average number of programs waiting for a CPU over the last 1, 5 and 15 minutes: above the number of CPU cores (8 here), the machine is busy.
- **The performance gate** is the last block, with two groups per provider: one for the no-op run, one for the line that is redirected. Each line is `pass` or `FAIL` with what was measured and what was allowed. A failing run exits with status 1 and says what to do.

**Known costs.** Part of the hook's cost is not its own work but the cost of starting the program. Since activation and rollback (the install self-test, in `crates/babylon/src/self_test.rs`), the `babylon` binary uses Rust's `std::process::Command` to start other programs. Linking it makes macOS's dynamic loader bind about 26 more system functions every time the program starts, hook runs included, though a hook never starts another program. That costs about 1.5 million instructions, about 0.1 ms, measured as the rise from 15.8 to 17.3 million instructions and from a time ratio of 1.18 to 1.25. The baseline recorded then, 17.5 million, also counts the comparison of the registry with its snapshot that every installed hook makes, about 0.2 million more, which the benchmark's fixture measures since it took the shape install leaves. The start-up cost was accepted and recorded in the baseline: avoiding it would need `unsafe` code or a separate hook binary, and `babylon doctor` must start programs anyway. Ticket #19's health checks then grew the binary from about 819 KB to 918 KB, and the fixes after its review to about 935 KB. Loading the larger binary at start costs about 0.55 million instructions on every hook start. `babylon --version` alone shows the same rise, and no health work runs on the `PreToolUse` path. That cost was accepted too, and the baseline was re-recorded at 18.1 million. The absolute quiet-machine targets still hold with a wide margin: p95 1.91 ms against 10 ms, and p99 1.95 ms against 20 ms, at a load average of about 3. Codex's run was first recorded later, at 18.36 million, in a session where Claude Code's measured 18.29 million against its committed 18.06: the two runs differ by about 0.07 million, and Claude Code's baseline was kept as it was.

The *baseline* is `crates/babylon/benches/baseline.toml`: the numbers a no-op hook measured when it was last recorded, under `[claude]` and `[codex]`, one table per provider. The redirected runs are under `[claude_redirect]` and `[codex_redirect]`. It changes only through `just bench-baseline`, so a change to it is a deliberate commit that a reviewer sees. Run that recipe when the hook has genuinely become more expensive for a reason you accept, not to make a failing performance gate pass.

A busy machine can disturb a run for a while, so a failing instructions or peak-memory check is measured once more, from scratch, after a 10 second wait, and the performance gate fails only if the second attempt fails too. When that happens the output says which provider's run `exceeded the limit; re-measured`, and the heading line of that provider's group in the verdict ends `, on the second attempt`. A real regression fails both attempts. The time ratio is never re-measured.

`just install` runs only the instructions-and-memory half of the performance gate (`work` in the benchmark program), so installing while other agents are working does not fail on timing.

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
- **Workspace**: several crates built together, sharing one `Cargo.lock` and one set of settings in the top-level `Cargo.toml`. Both binaries use `babylon-shared` for what they share, so far reading a worktree's git layout; `statusline` does not depend on `babylon`, so a broken harness build cannot break the statusline ([ADR 0013](docs/adr/0013-two-crates-no-shared-core.md), amended by [ADR 0020](docs/adr/0020-statusline-shared-core-and-provider-adapters.md)).
- **Dependency** and **lockfile**: a dependency is another crate this code uses. `Cargo.lock` records the exact version of each, so every build uses the same ones. It is committed to Git.
- **Edition**: a set of Rust language rules chosen per crate. This repository uses the 2024 edition, the newest.
- **Lint**: a warning about code that compiles but is likely wrong or unclear. `clippy` adds hundreds beyond the compiler's own.
- **Release profile**: the settings for optimised builds. Here it turns on *link-time optimisation* (optimising across all the code at once), uses *one codegen unit* (compiling the program as one piece, which is slower to build but produces faster code), makes a *panic* (Rust's crash on an unrecoverable error) *abort* the process at once, and *strips* debugging symbols. The result is small binaries that start fast.
- **Benchmark**: a program that measures how fast or how large another program is, instead of checking what it does. `cargo bench` builds and runs the ones listed under `[[bench]]` in a crate's `Cargo.toml`. Babylon's has `harness = false`: the *harness* is the test framework Cargo wraps around a program by default, and this one supplies its own `main` instead.
