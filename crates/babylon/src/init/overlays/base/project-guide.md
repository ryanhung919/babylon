## Setup

The one prerequisite is [`just`](https://just.systems/man/en/packages.html), which runs the project's recipes. After cloning:

```sh
just setup
just check
```

## Recipes

| Recipe | What it does |
| --- | --- |
| `just setup` | Installs the tools that are missing and the dependencies, and activates the Git hooks. |
| `just dev` | Runs the project. |
| `just check` | Runs everything CI runs: the format check, the linter, the type checker, the tests, and whether the subagents' files match their catalog. |
| `just fmt` | Formats the code. |
| `just lint` | Runs the linter and the type checker. |
| `just test` | Runs the tests. |
| `just agents` | Writes the subagents' files for Claude Code and Codex from `docs/agents/roles.toml`. |
| `just build` | Builds the project for distribution. |

## Commits

Titles follow [Conventional Commits](https://www.conventionalcommits.org), such as `feat: add a login page`. [`lefthook`](https://lefthook.dev) checks the message and the staged files, where `just setup` found it or could install it. CI runs `just check` either way.
