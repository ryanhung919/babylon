# PROJECT_NAME

## Setup

The one prerequisite is [`just`](https://just.systems/man/en/packages.html), which runs the project's recipes. After cloning:

```sh
just setup
just check
```

## Recipes

| Recipe | What it does |
| --- | --- |
| `just setup` | Installs what the project needs. |
| `just dev` | Runs the project. |
| `just check` | Runs everything CI runs: the format check, the linter, the type checker and the tests. |
| `just fmt` | Formats the code. |
| `just lint` | Runs the linter and the type checker. |
| `just test` | Runs the tests. |
| `just build` | Builds the project for distribution. |

## Commits

Titles follow [Conventional Commits](https://www.conventionalcommits.org), such as `feat: add a login page`. Where [`lefthook`](https://lefthook.dev) is installed and active, it checks the message and the staged files. CI runs `just check` either way.
