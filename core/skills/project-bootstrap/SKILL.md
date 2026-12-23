---
name: project-bootstrap
description: Create a new project with `babylon init`. Use when the owner asks to create or scaffold a new project, initialize a repository, or bootstrap an application that does not exist yet. Features, packages and dependencies inside an existing project are ordinary development, outside this skill.
---

# Project bootstrap

One command provisions, verifies, commits and pushes a new project, set up as the owner wants it:

```
~/.local/bin/babylon init <name> --python|--typescript|--rust [--fastapi|--nextjs] [--local] [--dry-run]
```

## 1. Settle the choices with the owner

Take what the request already says and ask for the rest in one message. `init` never guesses a profile, and neither do you.

- **Name**: the folder under the projects root, the package and the GitHub repository all take it.
- **Profile**: exactly one of `--python`, `--typescript` and `--rust`.
- **Framework**: none, `--fastapi` with `--python`, or `--nextjs` with `--typescript`.
- **GitHub**: a private repository, created and pushed to, unless the owner wants the project on this machine only: `--local`.

Done when the owner has stated or confirmed the name, the profile, and the framework or that there is none.

## 2. Show the dry run

Run the command with `--dry-run` and show the owner the steps it prints, the GitHub ones included. It changes nothing. When it refuses, give the owner its reason and return to step 1.

Done when the owner has seen the steps of exactly the command you will run.

## 3. Create the project

Run the same command without `--dry-run`. It asks no questions and can take minutes.

When it fails, what it says decides:

- **It names a step**: put the cause right and run the same command again. It resumes at that step.
- **It names no step**: it refuses what was asked, such as a name that Python, `cargo` or a tool uses already. The dry run does not find those. Give the owner the reason and return to step 1.
- **The name is taken on GitHub**: ask the owner, who alone settles it. Never rename, delete or change a repository. `--local` ends the run with the project on this machine only.

Exit 0 can come with warnings on standard error, such as Git hooks that are not active. Pass each one on to the owner.

Done when it exits 0. Tell the owner where the project is, then work inside it by its own instructions.
