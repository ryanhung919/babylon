# Hooks file fixtures

`owner.json` is a stand-in for a `~/.codex/hooks.json` shaped like the
owner's, written by hand and not a copy of it. It keeps what the real
file has:

- a `description` beside `hooks`, the only two top-level keys Codex
  accepts;
- several groups under one event: a sound hook with a `matcher`, and
  another program's entries with a `timeout` and a `statusMessage`;
- an event Babylon registers no hook for (`Stop`), with a group written
  on one line and a group of its own;
- a `SessionStart` that already has another program's group.

`owner.installed.json` is that file after `babylon install`, written by
hand: Babylon's group is added at the end of `PreToolUse` and of
`SessionStart`, and nothing else differs. Every other group keeps its
position, which is what Codex keys an entry's trust by.

`created.json` is the file install creates where `~/.codex` has no
`hooks.json`, written by hand: `hooks` is its only top-level key.
