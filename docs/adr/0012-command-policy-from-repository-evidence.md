---
status: accepted
---
# Command policy enforces the repository's own package manager and allows whatever it cannot read

Being a project never turns Babylon's own defaults on. Inside a project, the nearest manifest, lockfile or `packageManager` declaration at or above the command's effective directory decides which package manager the repository uses, and the rivals of that manager are refused with the equivalent command named. A `pnpm-lock.yaml` means `npm`, `npx` and `yarn` are refused; a `uv.lock` means `pip`, `python -m pip`, `python -m venv`, `virtualenv` and `poetry` are refused. The rule is symmetric: in a cloned repository that declares npm or pip, `pnpm` and `uv` are the rivals, so Babylon never migrates a repository's tooling by accident. A `justfile` with no `Makefile` beside it means `make` is refused in favour of `just`. Babylon's own defaults (pnpm, uv, just) apply only in a greenfield directory. Evidence wins there too: a default fills only an ecosystem with no evidence at all, so a conflict, a manager Babylon does not know or a `Makefile` leaves that ecosystem undeclared. A sign of other Python tooling that names no manager (`requirements-dev.txt`, a `requirements` folder, `Pipfile`, `setup.py`, `setup.cfg`, `environment.yml`) withholds the uv default and does nothing else: it is not evidence and does not stop the search for some. Evidence above a greenfield directory does not count, even when a repository there holds it. Another repository nested below a greenfield directory gets no defaults, only what its own files declare. Everywhere else policy is a no-op. Policy under-approximates: a false refusal stops legitimate work, so anything the hook cannot read confidently is allowed. This is the opposite bias to target resolution (ADR 0010), where a false positive costs only one delivery.

## Considered options

- **Every project gets Babylon's defaults.** Would impose pnpm and uv on a team repository such as Argus. Rejected.
- **Also police unmanaged execution** (bare `python`, `pytest`, `ruff` without `uv run`). High false-positive rate, and repository instructions already cover it. Rejected.
- **A one-off bypass the agent can use.** It becomes the habitual path. Rejected: a durable exception is a per-project override in `projects.toml`, which covers the project's own repository and its worktrees but not another repository nested in it, and a one-off is run by the human.

## Consequences

- **Recognition.** A small quote-aware tokenizer splits compound commands and matches a package manager only in command position, so `echo "npm install"` passes. It looks through `env`, variable assignments, `command` and `time`. It does not inspect `sh -c` strings, substitutions or scripts.
- **Effective directory.** A literal `cd` earlier in the same command moves it; otherwise it is the payload's working directory. If it cannot be determined, the command is allowed. That includes a folder that is not there when the hook runs, because the line may be about to fill it (`git clone … && cd …`), and a `cd` in braces, an `if`, a loop, a pipeline or a background list, whose effect depends on control flow or on the shell. What follows a `git clone` or `gh repo clone` in the line is allowed too: the clone may bring the evidence that decides.
- **Robustness.** The tokenizer is total: no input may panic it, because a crash in an enforcement hook blocks the operation (ADR 0005). It is tested against a corpus of real commands with hand-written verdicts and by property tests over arbitrary input.
- **No standards file.** The rules are a typed table in the binary and scaffold choices live in templates, so there is no third file to keep in sync with them.
- **Refusal only.** Policy never rewrites a command.
- **Scratch directories are never policed**, because greenfield defaults apply only directly under the projects root. A repository cloned into the projects root is a project at once, so its own package manager is enforced from the first command (ADR 0018).
- **The global "use uv, fnm, pnpm" rule was removed** from the shared working rules when policy shipped. Policy enforces it where it is true, and the line was wrong in a repository that declares another manager. Nothing enforces its `fnm`: a Node version manager is no package manager.
