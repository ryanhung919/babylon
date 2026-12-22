---
status: accepted
---
# Every provider is reached through one boundary, and Codex gets a hook adapter

ADR 0011 built one hook adapter, for Claude Code, and said a second would come when Codex use became regular. It has: the owner works in both. Codex 0.179 also has what enforcement needs, seen live (`docs/hooks.md`): hooks on the same events, a payload shaped like Claude Code's, and an entry setting that makes a failed hook block the call.

So the foundation stops being Claude Code's. Whatever `babylon` does for a provider (answer its hooks, register with it, check it, verify itself on it) it does for each provider on the machine, and what differs between providers is confined to one place.

- **One boundary, `Provider`.** It is an enum in `crates/babylon/src/provider.rs` with one variant per provider. Everything that knows a provider's formats, files or programs is under `crates/babylon/src/provider/<name>/`. The rest of `babylon` reaches a provider only through `Provider`'s methods: its hook table, reading a payload, answering, its registrations, whether it is installed, its version, its fixtures. `just lint` fails when code outside that folder names a provider's module.
- **An enum, not a trait.** The providers are a closed set known when Babylon is built. Each method is one `match`, so adding a variant makes the compiler list every place the new provider must fill. That is the whole reason for the boundary, and a trait object would give it up.
- **What providers share is written once.** The event and decision types, the dispatcher, scope, health, the self-test and upkeep name no provider. Nor do the mechanics Claude Code and Codex agree on: one JSON object on standard input, exit status 0 with nothing written for "no objection", exit status 2 with the reason on standard error for a block, the whole response serialized before its first byte is written, and the text-preserving edit of a `hooks` object. An adapter is what is left: its hook table, how its tool names and inputs become Babylon's tools, and where and how it is registered.
- **Every provider is named on the command line**, as for the statusline (ADR 0020), never guessed from the payload and never a default: `babylon hook claude`, `babylon hook codex`. No provider is the main one with the others added on; the same holds for check names (`claude-hooks`, `codex-hooks`), the live suite and the upkeep record. `babylon hook` with no provider is the string Claude Code's entries held before this ADR. It is the former command: install writes the named form, and the former one is still answered as Claude Code's and an entry holding it is still Babylon's, so settings written by an older release keep working until install rewrites them.
- **A managed command string changes over two releases.** Rollback moves the symlinks and leaves the provider's settings alone (ADR 0008), so the previous release must already answer and own the string the settings hold. Owning it means its install, uninstall and doctor treat an entry that holds it as Babylon's: a release that only answered it would, on uninstall, remove the program and leave the entries that run it. A release that answers and owns a new string is installed before one that writes it. Claude Code's named form went that way: one release answered and owned `babylon hook claude` while it still wrote `babylon hook`, and the next writes the named form and still answers and owns the former one.
- **Enforcement fails closed on Codex as on Claude Code** (ADR 0005): the `PreToolUse` entry carries `"onFailure": "block"` and a five-second timeout; `SessionStart` carries neither, so a failure there never stops a session.
- **Codex's hooks are registered in `~/.codex/hooks.json`**, when `~/.codex` exists, by the same rules as Claude Code's (ADR 0008): ownership by exact match on the managed command, nothing else in the file touched, an unchanged file not rewritten, the compare-and-replace edit. Babylon's group goes last in each event's list, because Codex keys an entry's trust by its position: a group put first would revoke the trust of every entry after it. Orca's own Codex folders are derived from `~/.codex` and are never written.
- **Babylon does not grant itself Codex's trust.** Codex runs a hook entry only once the owner has approved it, and skips it in silence until then. Approving is the owner's: after an install that adds or changes Babylon's entries, the owner runs `CODEX_HOME=~/.codex codex` and chooses "Trust all and continue": an approval given in a Codex that Orca started stays in that account's folder. Babylon writes no trust record (ADR 0008: it never bypasses a native trust mechanism). What it does is make the gap loud: install says when approval is owed, and health reports an entry that is not trusted.
- **Health is one set of checks, reported in whichever provider's session starts.** A Codex entry that is missing, duplicated, untrusted or switched off is a session-start notice in Claude Code too, which matters because an untrusted Codex hook cannot report on itself. At session start the check reads files only: Babylon's entries, and a trust record at each one's position. `babylon doctor` and upkeep also ask Codex itself (`hooks/list`, no model call), which catches a record that no longer matches the entry; upkeep records the answer for the session-start check to read.
- **Verification is per provider.** Contract fixtures are recorded from each provider, under its version. The self-test runs the candidate as each provider would. The live suite has a set of cases per provider, and the upkeep record holds a result per provider: the pair is the installed release and that provider's version, with the same three results and retry rules (ADR 0019). A provider that is not installed is skipped everywhere.
- **Codex's tools map onto Babylon's by what they touch.** `Bash` is a shell command, which is also how Codex reads and searches files (ADR 0001). `apply_patch` touches every file its patch text names. An MCP tool and any other tool are as on Claude Code.

## What Codex cannot guarantee

Fail-closed on Codex holds for a hook that runs. These are outside it, and Babylon does not claim otherwise:

- an entry that is untrusted, modified or switched off, and `[features] hooks = false`: reported by health;
- a `hooks.json` Codex cannot read: it drops the whole file, and `doctor` reports a file it cannot read either;
- hosted tools such as web search, which fire no hook.

## Adding a provider

1. Record its real hook payloads as fixtures, and what blocks a call, in `docs/hooks.md`.
2. Add a variant to `Provider` and fill each method the compiler names, in `provider/<name>/`.
3. Add its cases to the live suite and its fixtures to the self-test.
4. Say in `docs/hooks.md` what it cannot guarantee.
5. Declare its capabilities and its dialect description (ADR 0022), and pass the contract suite.

## Consequences

- ADR 0011 is superseded on "only the Claude adapter is built"; its three seams stand, and the adapter seam is this boundary. Agent identity on Codex is `(codex, session_id, agent_id)`: a subagent reports its parent's `session_id` and its own `agent_id`.
- ADR 0005's scope line, "Claude is the primary implementation target", is replaced: the foundation's hooks are built for both. Unlike Claude Code, Codex blocks malformed JSON printed with exit status 0.
- ADR 0008 is amended: install also writes `~/.codex/hooks.json`. It still writes no trust.
- ADR 0019 is amended: upkeep verifies a pair per provider, and watches nothing new, since `codex` is a symlink in `~/.local/bin` like `claude`.
- ADR 0020's "hooks stay Claude-only" ends here. The statusline's own adapters stay in the `statusline` crate; `babylon-shared` still holds only what both binaries use, and the hook boundary is `babylon`'s alone.
- Epic 1's spec (#1) is reworded to name no provider.
- This covers the foundation: the hook entry point, registration, health and verification. Delivering instructions on Codex is decided with epic 3, where a Codex adapter must first satisfy the delivery invariant of ADR 0002 and gets its own discovery dialect (ADR 0007).
- One suite run on Codex is a handful of short sessions on the owner's Codex plan, per Codex update and per install.
