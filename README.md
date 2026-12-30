# Babylon

One set of rules for every coding agent, in every repository. Babylon runs inside the hooks of Claude Code and Codex: it gives an agent a repository's instructions before its first file edit there, and refuses commands that break that repository's rules.

[![CI](https://github.com/ryanhung919/babylon/actions/workflows/ci.yml/badge.svg)](https://github.com/ryanhung919/babylon/actions/workflows/ci.yml)

## Why

An agent loads the instructions of the folder it was started in. When it moves to another repository, it works there without that repository's rules, and it loses rules it had when its context is compacted. Written rules are also only advice: "use pnpm here" does not stop `npm install`. Babylon turns both into checks that run before each tool call.

## What it does

An agent's first file edit in a project is refused once, with that project's instructions. A read or a shell command runs, and gets them with its result.

```text
babylon hook: This operation did not run: it needs the repository instructions below, which you did not
have yet. Read them, then retry it in your next response.

--- CLAUDE.md ---
# Shop

Prices are integers in cents.
```

A command that breaks the repository's own evidence is refused, with the one to run instead:

```text
babylon hook: Babylon refused this command and nothing in it ran: run `pnpm add axios`, not
`npm install axios` (pnpm is declared here by packageManager in ~/Projects/shop/package.json).
```

- **Context**: tracks which instructions each agent and subagent holds, and gives the main agent them again after compaction ([what agents are told](docs/agent-rules.md)).
- **Guardrails**: package managers, Git identity and AI attribution in commits ([the rules](docs/agent-rules.md#command-policy)).
- **Scaffolding**: `babylon init <name> --python|--typescript|--rust` creates a project with linting, tests, Git hooks and CI, and pushes it to a new private GitHub repository ([details](docs/creating-projects.md)).
- **Upkeep**: when Claude Code, Codex or Babylon changes, a background job runs real sessions of the agent and reports a hook that no longer works ([details](docs/upkeep.md)).
- **Spend**: `babylon spend` shows where Claude Code usage went, by project, agent, model and kind of step ([details](docs/spend.md)).
- **Eval**: `babylon eval` has an agent do a closed ticket again, away from the real fix, and judges it with hidden tests; `babylon compare` does so with two setups and says which to keep ([details](docs/eval.md)).
- **Prompts**: `babylon prompts` finds wording in rules, skills and agent files that costs tokens without better results ([details](docs/prompts.md)).
- **Verify**: `babylon verify` runs a repository's own check, prints a few lines, and does not run it again for the same code ([details](docs/verify.md)).
- **Statusline**: one design for both agents, served to Codex over MCP ([specification](docs/statusline.md)).

## How it works

```mermaid
flowchart LR
    A[Claude Code] -->|hook payload| C[Provider adapter]
    B[Codex] -->|hook payload| C
    C --> D[Which project does this call touch?]
    D --> E{Rules broken?}
    E -->|yes| F[Refuse, name the right command]
    E -->|no| G{Instructions held?}
    G -->|no| H[Deliver them; refuse a file write once]
    G -->|yes| I[Say nothing, let it run]
```

The core knows nothing about either agent. Each one is an adapter that turns its payloads into the same questions, and a lint check keeps provider names out of the core. The decisions that shaped it:

- **It fails closed.** If the hook crashes or hangs, the tool call is blocked, and a rollback command stays reachable ([ADR 0005](docs/adr/0005-enforcement-hooks-fail-closed.md)).
- **Delivery is confirmed, not assumed.** Instructions count as held only once a later model response proves they were in the request ([ADR 0002](docs/adr/0002-delivery-is-confirmed.md)).
- **Evidence beats defaults.** A lockfile or `packageManager` decides which tool is right, and a command Babylon is unsure of runs ([ADR 0012](docs/adr/0012-command-policy-from-repository-evidence.md)).
- **Speed is gated on work, not milliseconds.** A time limit fails at random on a busy machine, so the gate checks CPU instructions, peak memory and the ratio to an empty program ([ADR 0017](docs/adr/0017-performance-gated-on-load-independent-measures.md)).

The hook runs before every tool call. When it has nothing to say it takes about 1.4 times as long as starting an empty program: about 2 ms on a quiet Apple M2, and 4 ms (6.6 ms at p95) while other agents keep the machine busy. It uses 1.1 MiB of memory ([how it is measured](docs/performance.md)).

## Getting started

You need macOS on Apple Silicon, [Homebrew](https://brew.sh), and Claude Code, Codex or both.

```sh
brew install just
git clone https://github.com/ryanhung919/babylon && cd babylon
just setup     # Rust toolchain and tools; no prompts, no sudo
just check     # format, lint and tests
```

`config/projects.toml` is my own registry. Any Git repository directly under `~/Projects` is a project without being listed, so delete my `[[project]]` and `ignore` entries, and add only repositories kept elsewhere. Then:

```sh
just build
target/release/babylon install --launchd   # edits ~/.claude/settings.json and ~/.codex, keeping your entries
target/release/babylon doctor              # says what is left to do, and how
```

Codex runs the hooks only after you [approve them](docs/installing.md#codexs-approval). `--launchd` starts a background job that runs short sessions of your agents after each of their updates, which spends tokens (under a cent for Claude Code). `just uninstall` takes out the hooks, the job and the programs.

I use `just install`, which first runs every check and a performance gate whose baseline was recorded on my Mac.

### Recovering from a broken Babylon

Because it fails closed, a broken build blocks your agents. In a terminal, go back to the previous release, or remove Babylon:

```sh
~/.local/bin/babylon-previous rollback
~/.local/bin/babylon uninstall
```

If neither starts, [remove the hook entries by hand](docs/installing.md#recovering-from-a-broken-babylon).

## Security

Babylon is a reliability tool, not a security boundary. It trusts every repository in your projects folder: a cloned one has its instruction files given to your agent, and a symlinked one is followed even out of the repository. Naming a project's path in any tool call is enough. Command rules are best effort and can be bypassed. Keep your agent's own permissions and sandbox on.

## How it was built

This is a personal project and I'm not taking contributions, but you're welcome to read it, download it or fork it. I set the specifications and made the 22 [architecture decisions](docs/adr/), and coding agents wrote the Rust from tickets. A separate reviewer agent checked the work before it merged ([the workflow](docs/agents/orchestrator.md)). The tests run the real binary in scratch home directories, and a live suite runs real Claude Code and Codex sessions.

## Documentation

| Read | For |
| --- | --- |
| [Agent rules](docs/agent-rules.md) | what agents are told, and what is refused |
| [Installing and recovering](docs/installing.md) | every file that changes, Codex's approval, rollback |
| [Working on Babylon](docs/development.md) | commands, checks, layout, Rust terms |
| [Hooks](docs/hooks.md) | what each agent's hooks do, as observed |
| [Glossary](GLOSSARY.md) | the words this project uses |

## License

[MIT](LICENSE)
