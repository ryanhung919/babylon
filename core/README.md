# What the owner gives every agent

The one copy of the instructions and skills that reach Claude Code and Codex in every session. They hold the owner's own working rules, so read them as an example rather than a default.

## After editing a rule

Run this in the Babylon checkout, then commit:

```sh
just rules
```

The agents read `built/`, not the files you edit, so until you run it nothing changes for them. A commit is refused while `built/` is out of date or not staged with your edit.

For a new agent or Codex account, give `agents.toml` its table or home folder and run `just link-rules` instead. It also links the files into each agent's home, and leaves anything that is not a link to them alone. The `rule-links` check of `babylon doctor`, also run at session start, names a place that lacks its link.

## What is here

| File | What it is |
| --- | --- |
| `BABYLON.md` | the rules every agent gets |
| `parts/` | rules for one agent, or that agents load in different ways |
| `agents.toml` | what each agent's file is built from, and where it is linked |
| `built/` | one complete file for each agent, written by `just rules` |
| `skills/` | embedded in the binary; `babylon install` puts them in place |
