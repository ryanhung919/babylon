# Settings fixtures

`owner.json` is a scrubbed, shortened stand-in for the owner's real
`~/.claude/settings.json` (read on 2026-12-18). It is not a copy: it has
fewer top-level keys and fewer hook events than the real file. It keeps
the real file's structure and one or more of each kind of entry in it:

- two-space indentation;
- objects of settings (`env`, `attribution`, `permissions` with a list of
  rules and a list of folders, `enabledPlugins`, `modelSettings`) and
  plain values of each type (text, number, `true`/`false`);
- hooks on six events: the sound hooks (a plain command, with and without
  a `matcher`), the context-budget and send-guard hooks (commands with
  quotes and `$HOME` in them, one with a `timeout`), another tool's long
  shell one-liner on most events, with a `"*"` matcher, without one, and
  once with `async`;
- events with one group and with several, including a `PreToolUse` and a
  `SessionStart` that already have other programs' groups;
- a `statusLine` whose command is a long shell script.

Everything personal is replaced: environment values, private paths,
plugin names and the other tool's hook script.

`owner.installed.json` is that file after `babylon install`, written by
hand: Babylon's group is added at the end of every event of the hook
table, and nothing else differs. The command in it is the
managed command string, `~/.local/bin/babylon hook claude`, which is the
same on every machine. The `statusLine` is not Babylon's, and install was not given
`--replace-statusline`, so it stays.

`owner.former.json` is `owner.installed.json` as a release before ADR 0021
left it, written by hand: its two entries run the former command,
`~/.local/bin/babylon hook`, which named no provider, it has no entry for
any other event, which no such release registered, and nothing else differs. It is the file an upgrade starts from.
