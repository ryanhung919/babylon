# Installing, approving and recovering

What `babylon install` and `babylon uninstall` change on the machine, the one approval Codex needs, and the way back from a broken build.

## Installing and uninstalling

Agents run these; the owner never has to ([ADR 0016](adr/0016-operated-by-agents-and-hooks.md)). Neither command asks a question.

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
| Writes the *upkeep job file* | `~/Library/LaunchAgents/dev.babylon.upkeep<home>.plist` | The launchd job that starts upkeep (see [Upkeep](upkeep.md#upkeep)). It holds absolute paths for this home and checkout, since launchd expands no `~`, and its name holds the home's path, so a scratch home's job can never be the owner's. An unchanged file is not written again. A job file that cannot be written is a warning: the hooks are what matters, and `babylon doctor` reports it. |
| Installs the *`project-bootstrap` skill* | `~/.local/share/babylon/skills/project-bootstrap/` | The workflow an agent follows to create a project. Its text is `core/skills/project-bootstrap/SKILL.md`, embedded in the binary. Links to that folder go into `~/.agents/skills` (which Codex reads) and `~/.claude/skills`. Anything else of that name in either folder is yours: install says so and leaves it, and so does uninstall. A skill that cannot be written or linked is a warning. |
| Loads the job, with `--launchd` only | launchd | Tells launchd about the job, unloading an older one first, and prints whether it was loaded. Only `just install` passes `--launchd`; a plain `babylon install`, as every test and the live suite's scratch installs run it, starts no `launchctl`. A job that cannot be loaded is a warning too. |

These places are fixed; no environment variable moves them. Babylon manages three settings files: `~/.claude/settings.json` and, when Codex is installed, `~/.codex/hooks.json` and `~/.codex/config.toml`. When `CLAUDE_CONFIG_DIR` is set, which makes Claude Code keep its settings in another folder, both commands refuse and change nothing. Install and uninstall do not read `CODEX_HOME`: Orca, which starts Codex with `CODEX_HOME` set to a folder of its own per account, copies `~/.codex/config.toml` into that folder each time it opens a Codex session, so Babylon never edits Orca's folders. `babylon doctor` reads `CODEX_HOME` only to check the copy there: the statusline entries in that folder's `config.toml`, and what Codex started with that folder says of Babylon's hook entries.

The settings file is edited as text, a few lines at a time, so everything else in it stays byte for byte as it was: other hooks, permissions, key order and indentation, the file's permissions, and a symlink if the file is one. An entry is Babylon's only if its command is exactly Babylon's; nothing else is ever changed or removed. Running install again with the same build writes nothing. Before each change the file as it was is copied to `~/.local/state/babylon/claude-settings.backup.json`.

Install also makes Babylon's statusline Claude Code's: the `statusLine` setting runs `~/.local/bin/statusline claude`, with `refreshInterval` 60. A setting is Babylon's only if its `command` is exactly that. Its other options are yours: install keeps a `padding` or a `refreshInterval` you set.

| The `statusLine` setting holds | `babylon install` | `babylon install --replace-statusline` |
|---|---|---|
| Nothing | Adds Babylon's | Adds Babylon's |
| Babylon's | Leaves it, or puts back a `type` or `refreshInterval` it lacks | The same |
| Someone else's | Leaves it and says so | Saves it to `~/.local/state/babylon/claude-statusline.original.json`, then writes Babylon's |

The saved statusline is written only when one is replaced, so it survives repeated installs and upgrades. An install that finds the setting empty clears any saved one, so a copy left by a run that was killed can never come back later. `just install` does not pass `--replace-statusline`: replacing a statusline is the owner's choice, made once.

Codex gets the same rules in `~/.codex/config.toml`, edited the same way. Install adds an MCP server entry:

```toml
[mcp_servers.babylon-statusline]
command = "/Users/<you>/.local/bin/statusline"
args = ["codex"]
```

and selects it with `status_line_provider = { server = "babylon-statusline", tool = "statusline" }` under `[tui]`. The command holds the home directory's full path, because Codex starts it without a shell and does not read `~`. The server entry is Babylon's only if its `command` and `args` are exactly these; an entry of that name that runs anything else makes install refuse. Other options you add to it, such as an approval of its tool, stay until the entry is taken out. The selection is Babylon's if it names that server. When the selection is someone else's and `--replace-statusline` is not given, install adds nothing to Codex at all and takes out a server entry an earlier install left, since Codex starts every server entry in every session and this one would run for a statusline that is not shown. With the flag, the selection is saved to `~/.local/state/babylon/codex-statusline.original.toml` first; the file as it was is copied to `~/.local/state/babylon/codex-config.backup.toml` before each change. Without `~/.codex`, install changes nothing for Codex and says so in one line.

`babylon doctor` checks both registrations, only reading. Its `claude-statusline` check fails when the `statusLine` setting is missing, or runs Babylon's statusline without a `type` or `refreshInterval`. Its `codex-statusline` check, where `~/.codex` exists, fails when `~/.codex/config.toml` lacks Babylon's server entry or selection, holds Babylon's server entry beside a selection of the owner's (Codex would start it in every session for nothing), has that entry turned off with `enabled = false`, or cannot be read as TOML. The fix is `just install`, except that only you can turn the entry on again. A statusline that is someone else's, which install keeps without `--replace-statusline`, is the owner's decision: both checks pass and say nothing about it. When `CODEX_HOME` is set in doctor's environment, as Orca sets it for Codex, and `~/.codex/config.toml` holds Babylon's entries, `codex-statusline` also fails if the configuration in that folder does not hold them. For a folder of Orca's, under `~/Library/Application Support/orca/codex-accounts/`, a new Codex session in Orca copies them in from `~/.codex/config.toml`; for any other folder the owner copies them, since Babylon registers only in `~/.codex/config.toml` (see [docs/statusline.md](statusline.md), "Observed on Codex 0.179.0").

Before any change, install checks that each settings file, saved statusline and install record it will write can be written, by opening it and by making and removing a file beside it, so a folder that is locked, owned by another user or on a read-only volume stops install before it starts rather than half-way.

Claude Code and other programs may rewrite the settings at any moment, and they do not wait for Babylon. Babylon therefore reads the file again just before it replaces it, and starts over if it changed. A settings file that exists but is empty, or is not valid JSON, is taken for a file another program is in the middle of writing, never for "no settings": Babylon reads it again for up to a second, then refuses and changes nothing. A file that is meant to hold no settings holds `{}`. A missing file is created.

`babylon uninstall` takes the hook entries out of the settings first, and Babylon's statusline in the same rewrite: the saved statusline goes back in its place, or the setting is removed when none was saved. A statusline that is no longer Babylon's, because the owner set another one since, is left as it is. Either way the saved statusline is then deleted, since nothing needs it any more; one that could not be read when it was needed is left, and uninstall names it. It does the same in `~/.codex/config.toml`: it takes out Babylon's server entry, puts the saved selection back while the selection is still Babylon's, and also takes out a selection that names `babylon-statusline` after its entry was removed (with `codex mcp remove`, say), since it would point at nothing. It checks both files can be rewritten before it changes either. A Codex configuration that cannot be read, or that names Babylon's server but is not valid TOML after a second's wait, is left with a warning saying what to delete by hand, and uninstall goes on, since uninstall is how a broken install is taken off the machine. Then it removes the upkeep job file, the symlinks, its links to the `project-bootstrap` skill, the releases, the skill and the install record, and prints a line for each thing it removed. With `--launchd`, which `just uninstall` passes, it also asks launchd to unload the job, once the hook entries are out and just before it removes the job file. Without it, it starts no program: when it removed a job file, or `just install` had loaded the job, it prints the `launchctl bootout` command that unloads it, since launchd loads every file in `~/Library/LaunchAgents` at login by itself and may have the job loaded until the next one (with the job file gone, launchd drops the job then). The settings end up as they would have been without Babylon, with one limit: Babylon removes a `hooks` section, or an event's list, that its own entry leaves empty, so settings that started as `{"hooks": {}}` or `{"hooks": {"PreToolUse": []}}`, or with no file at all, end up as `{}`. If the entries cannot be removed (the settings file is not valid JSON, say), it stops there and the binaries stay, because a hook entry that names a missing program blocks every tool call.

A project's own `.claude/settings.json` or `.claude/settings.local.json` can hold a managed hook entry too: a handler whose command is exactly `~/.local/bin/babylon hook claude`, or `~/.local/bin/babylon hook` as an older release wrote it. Install never edits those files; it warns about each one, because the hook would then run twice. Uninstall takes the entry out of each of them as well, with the same edit and the same check as for your own settings, before it removes anything else: left behind, the entry would name a program that is gone, and block every tool call in that project. It prints a line for each file it changed, with where the copy of the file as it was is kept (`~/.local/state/babylon/claude-settings.backup.<checksum>.json`). It looks in the checkout and in every project the registry gives. If one of those files cannot be edited safely (it is read-only, or is not valid JSON, even after a second's wait for a program that may be writing it), uninstall names it and changes nothing: put the file right or delete it, and run uninstall again. If the install record or the registry cannot be read, uninstall searches what it still can (each release keeps a copy of the record, and the last-known-good snapshot stands in for the registry), warns about what it could not search, and goes on.

A handler that runs Babylon under any other spelling is not Babylon's, so uninstall leaves it and warns. If its `onFailure` is `block`, as in an edited copy of Babylon's own `PreToolUse` entry, every tool call it runs for is blocked until you delete it.

**When hooks are turned off.** Claude Code runs no hook, and shows no statusline, where `disableAllHooks` is true. `babylon doctor` names the file that sets it: its `claude-hooks` check for your own settings and managed ones, its `project-settings` check for a project's.

**A known limit during an install.** Activation renames a new symlink over the old one, which is one step, so `~/.local/bin/babylon` is never missing. On some macOS versions (seen on the CI runner, not on macOS 27), a program that looks the path up at the very instant of that rename is told "Invalid argument", although the old and the new program both exist. If a hook starts in that instant, Claude Code blocks that one tool call with an error; the next call works. Babylon cannot prevent it, and it can only happen while an install or a rollback is running.

## Codex's approval

Install registers Babylon's five hook entries in `~/.codex/hooks.json`, and uninstall takes them out before the programs they run; the file is removed only if install created it and nothing else is in it. The `PreToolUse` entry carries `"onFailure": "block"`, so a hook that fails blocks the call, as on Claude Code.

**Codex runs a hook entry only once you have approved it, and skips it without a word until then.** Babylon never approves itself: it writes no trust record ([ADR 0021](adr/0021-providers-behind-one-boundary.md)). So after an install that added or changed a Codex entry, which install says in its report, run `CODEX_HOME=~/.codex codex` and choose **Trust all and continue** if it asks. Until you do, Codex may run without Babylon, or may refuse file changes in projects, depending on which entries it already trusts. After a first install it trusts none, so **Codex runs unguarded**. After an upgrade that adds entries, the `PreToolUse` entry you approved before may still run, but without the new `PreModelRequest` entry Babylon never learns that Codex has read the instructions it gave, so **Codex's file changes are refused** in every project whose instructions Codex did not load itself when the session started. Install does not say which, because your approvals can stand in a folder or a profile it does not read. Approving ends both. An install that changes nothing asks for nothing. Babylon's group is the last of each event's list because Codex keys an approval by the entry's position: put first, it would revoke the approval of every entry after it.

If you use Orca, approve with that command and then open a new session in Orca: an approval given inside an Orca session is saved only in that account's folder ([Orca](hooks.md#orca)).

The `codex-hooks` check of `babylon doctor` says when that approval is missing. It has two halves:

- **From the files, at every session start too**, in Claude Code's sessions as well as Codex's, since a hook Codex skips cannot report on itself. It fails when a managed hook entry is missing, repeated or written another way; when `hooks.json` cannot be read, or has a top-level key other than `description` and `hooks`, for which Codex drops the whole file; when `~/.codex/config.toml` holds no trust record at an entry's position, or the record says `enabled = false`; and when `[features]` has `hooks = false`.
- **From Codex itself, in `babylon doctor` only**, once the files give nothing to report. A trust record holds a hash of the entry as you approved it, which only Codex computes, so a record left behind by an entry that has since changed passes the first half. `doctor` starts `codex app-server` (found on `PATH`), asks it for its hook list, which calls no model, and fails for a managed hook entry Codex does not list, or does not report as `trusted` and turned on. With `CODEX_HOME` naming another folder, as in an Orca session, it then asks about that folder too. A `codex` that is not on `PATH`, ends early or does not answer within 10 seconds is reported on one line as "could not ask Codex"; `doctor` kills it and goes on.

Each failure names its fix. Most are yours alone: only you can approve an entry in Codex.

## Recovering from a broken Babylon

Babylon's hook runs before every tool call, and Claude Code blocks the call when the hook fails ([ADR 0005](adr/0005-enforcement-hooks-fail-closed.md)). A broken `babylon` therefore stops your agents from repairing it. This is the one thing you do yourself, in a terminal. `babylon install` prints the command every time it runs:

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

Install and rollback both write a new *installation identity* into the install record each time they change which release is active ([ADR 0009](adr/0009-live-config-with-last-known-good-registry.md)): the release's name, a dot and a number used once. State Babylon keeps between runs, such as the last-known-good registry snapshot, carries it, so state from before an install or rollback is never valid after it, even when the same release becomes active again. A hook also checks that the identity names the release it runs from, and trusts no kept state otherwise. If the registry is already broken when you roll back, the snapshot belongs to the release you left, so rollback carries it over: the release you roll back to checks the registry the snapshot holds by its own rules, and if that registry passes, it becomes the snapshot of the rolled-back release and the hooks keep answering from it. If it does not pass (a newer release may accept a registry an older one rejects), or there is no snapshot, nothing is carried over, the hooks block, and rollback's warning names the two ways out, neither of which your agent can take, because its tools are blocked: repair `config/projects.toml` in the checkout from a terminal outside the agent, or run `~/.local/bin/babylon uninstall`.

Install keeps the release that was active as the previous one only if it still starts (it must answer `--version`). Installing a fix over a broken release therefore leaves `babylon-previous` on the last release that worked.
