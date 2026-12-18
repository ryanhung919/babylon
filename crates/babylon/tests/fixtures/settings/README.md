# Settings fixtures

`owner.json` has the shape of the owner's real `~/.claude/settings.json`
(read on 2026-12-18): the same top-level keys in the same order, two-space
indentation, the sound hooks, the context-budget hook, another tool's long
shell hooks on most events, the statusline and the permissions. Everything
personal is replaced: environment values, private paths, plugin names and
the other tool's hook script.

`owner.installed.json` is that file after `babylon install`, written by
hand: Babylon's group is added at the end of `PreToolUse` and of
`SessionStart`, and nothing else differs. `{HOME}` stands for the home
directory, which a test fills in.
