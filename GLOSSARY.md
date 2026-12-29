# Babylon

The development control plane for Ryan's independent repositories: it resolves which repository instructions apply to a coding agent's operation, and provisions new projects, without owning the repositories it serves.

## Language

**Project**:
A repository Babylon governs: any git repository directly under the projects root, unless ignored, and any repository listed in the registry. Babylon itself is one. Being a project implies nothing about what an agent can access, is working on, or has loaded.
_Avoid_: Registered project, tracked repo, managed repo

**Registry**:
The one file that lists what location cannot tell Babylon: projects that live outside the projects root, per-project overrides, and folders to ignore.
_Avoid_: Project list, manifest

**Instruction chain**:
The ordered set of instruction versions that apply to a target path inside one worktree, as the target agent would natively discover them had it been started there.
_Avoid_: Context, rules

**Context epoch**:
A span of one agent's context window during which its delivered instruction chains are presumed still present. Compaction or a clear ends it. Every agent, including each subagent, has its own.
_Avoid_: Generation, session

**Compaction**:
A summarization of an agent's context that preserves task continuity: repositories the agent was working in remain relevant, but their delivered instruction chains are no longer present.
_Avoid_: Reset

**Clear**:
A context reset that discards the agent's task, so its previous repository associations carry no meaning into the next epoch.
_Avoid_: Compaction

**Target**:
A worktree that a tool operation touches, taken from the operation's working directory and the paths it names. One operation can have several, and an operation with none is outside Babylon's concern.
_Avoid_: Destination, scope

**First touch**:
The first supported tool operation, within a context epoch, that targets a worktree whose instruction chain has not been delivered to that agent.
_Avoid_: First access

**Gate**:
Babylon's decision at a first touch on how the instruction chain reaches the agent: by refusing a file write once, or attached to any other operation, which runs.
_Avoid_: Block, interceptor

**Emitted**:
The state of an instruction chain after Babylon has produced it for an agent but before any later event confirms the agent's model request included it.
_Avoid_: Sent, loaded

**Delivered**:
The state of an instruction chain once an event attributable to a later model response proves a request that included it completed. It does not mean the agent complied.
_Avoid_: Loaded, read, applied

**Acquisition** (designed, not built: ADR 0004):
An agent's explicit, read-only request to receive the instruction chain for a path or project without performing an unrelated operation. It uses the same gate and delivery state as a first touch and reports only hook participation and emission, never delivery.
_Avoid_: Load, preload, restore

**Hook participation** (designed, not built: ADR 0004):
The fact that Babylon's hook handled one specific invocation, shown to the stateless command by a marker the hook writes into the rewritten command. It proves nothing about what the model received.
_Avoid_: Success, confirmation

**Pending acquisition** (designed, not built: ADR 0004):
An acquisition whose chain was emitted earlier in the same model response, so the instructions cannot yet be relied on. It is not a successful acquisition.
_Avoid_: Queued, partial

**Enforcement hook**:
A native hook whose failure must stop the operation it guards, because it delivers repository instructions, or applies command policy or a Git conduct rule. It fails closed.
_Avoid_: Guard, interceptor

**Lifecycle hook**:
A native hook that only tracks agent state or adds a notice, such as at session start, compaction or turn end. A failure leaves the agent operating, and it fails open.
_Avoid_: Event hook

**Instruction version**:
One instruction file's content, identified by repository identity, repository-relative path and a content hash that also covers its resolved imports. The unit of delivery.
_Avoid_: Instruction file, revision

**Native-held version**:
An instruction version the provider's own loader placed in an agent's context when the epoch began, as the discovery dialect determines. Babylon does not emit it again within the same epoch.
_Avoid_: Preloaded, built-in

**Provider**:
A coding agent product Babylon integrates with: through its native hooks and its statusline: Claude Code and Codex. Code reaches one only through the `Provider` boundary (ADR 0021).
_Avoid_: Agent, vendor

**Adapter**:
The thin provider-specific translation between a provider's native contract and Babylon's own types: hook payloads and responses to events and decisions, or statusline telemetry to a readout and the lines back to the provider's output. A hook adapter also declares its provider's capabilities and discovery dialect, as data. It never discovers, hashes or governs (ADR 0022).
_Avoid_: Plugin, integration

**Readout**:
The provider-neutral values one statusline render shows: model, effort, repository, worktree, remaining context, the two quotas with their reset times, and the cache expiry, each of which may be unknown. An adapter fills it from its provider's telemetry; the shared rules turn it into the two lines.
_Avoid_: Status values, stats

**Discovery dialect**:
A provider's rule for which instruction files apply to a target, evaluated as if the agent had been started in the target's repository and honouring that provider's effective configuration and exclusions. Each provider describes it as data, and one discovery engine reads every description.
_Avoid_: Loader, parser

**Capability**:
A fact an adapter declares about what its provider lets a hook see or say, such as whether a tool event can carry context, which event marks a response boundary, or the size limit of a channel. The core reads capabilities in place of ever learning which provider an event came from.
_Avoid_: Support flag, provider feature

**Response boundary**:
The event that shows an agent's previous model response is finished and its next model request includes every tool output of that response: `PostToolBatch` on Claude Code, `PreModelRequest` for a sampling request on Codex. Emitted instructions become delivered at the first event attributable to a response after it.
_Avoid_: Batch boundary

**Receipt**:
The provider's own identifier that a tool call and the response boundary answering it both carry: the `tool_use_id` on Claude Code, the `turn_id` on Codex. It ties an emission to the boundary that can confirm it.
_Avoid_: Acknowledgement


**Command policy**:
Babylon's refusal of a package-manager command that contradicts the package manager the target repository itself declares, with the equivalent command named. Evidence always wins; where there is none for an ecosystem, Babylon's default stands in: pnpm beside a `package.json` and uv beside a `pyproject.toml` in a project or an unversioned folder, and pnpm, uv and `just` in a greenfield directory. Its subject is package managers; Git identity and attribution are the subject of the Git conduct rules. In a greenfield directory whose repository, if it has one, has no commit and no index yet, it also refuses a command that starts a project by hand, and a write that creates a manifest at its root, with the `babylon init` command named, unless the directory holds a repository directly below it or cannot be listed: `babylon init` starts no project there. It never rewrites a command.
_Avoid_: Linting, standards

**Git conduct rule**:
One of the owner's rules about Git identity and attribution. A command that breaks one is refused, with what to remove named, everywhere command policy applies, whatever the repository declares. Commit-message style is not one: the convention is the repository's.
_Avoid_: Git policy

**Projects root**:
The one configured directory under which new projects are created.
_Avoid_: Workspace, home

**Greenfield directory**:
A direct child of the projects root that has no manifest at its root and is neither listed nor ignored in the registry, whether or not the folder or a git repository already exists. The projects root itself counts. All of Babylon's defaults apply there, `just` included, which a project that is not greenfield does not get. Evidence in it still wins: a default fills only an ecosystem with no evidence at all and no sign of other tooling (a `setup.py`, say), and none applies in another repository nested below it.
_Avoid_: Empty project, new repo

**Unversioned folder**:
A direct child of the projects root that has a manifest at its root and is in no git repository yet, and is neither listed nor ignored in the registry: what a new folder is between its first manifest and `git init`. It is neither a project nor a greenfield directory, but command policy and the Git conduct rules apply there as in a project.
_Avoid_: Draft project

**Manifest**:
A file by which a repository declares a package and what it depends on: `Cargo.toml`, `package.json` or `pyproject.toml`. A lockfile is not one. It is the repository's own file, never one of Babylon's: the registry and the project index are not manifests.
_Avoid_: Package file

**Profile**:
The stack a new project is provisioned for: Python, TypeScript or Rust, optionally with one framework.
_Avoid_: Template, preset

**Project ID**:
The logical name of a project: its folder name unless the registry gives it another. It is not the repository identity the resolver uses to key instruction versions.
_Avoid_: Slug, repo name

**Project index**:
The model-facing snapshot of projects (ID, path, one-line description) emitted at session start, resume, clear and compact, after the command that creates a new one. It is discovery metadata, never repository instructions or policy; the registry remains authoritative at runtime.
_Avoid_: Manifest, project list

**Managed hook entry**:
A hook registration in provider configuration whose command exactly matches one in Babylon's canonical hook table. Only managed entries are added, updated or removed by install and uninstall. An entry holding a command an earlier release wrote is still Babylon's, and install rewrites it.
_Avoid_: Babylon hook, owned hook

**Hook trust**:
Codex's own record that the owner approved a hook entry as it is written, at its position in the file. Codex runs no entry without one and skips it in silence. Babylon never writes it; health reports a managed hook entry that lacks it.
_Avoid_: Hook allowlist

**Upkeep**:
The work that keeps an installed Babylon verified without anyone running a command: `babylon upkeep`, started by a launchd job, runs each installed provider's cases of the live suite whenever the installed release or that provider's version changes, and records each provider's result by itself. At each start it also asks Codex whether it runs Babylon's managed hook entries, and records the answer. Upkeep never installs.
_Avoid_: Maintenance, auto-update, self-update

**Upkeep record**:
The file under `~/.local/state/babylon/` where upkeep keeps what it found: for each installed provider, the pair of installed release and that provider's version the live suite last ran on, with its result; what Codex last answered when asked whether it runs Babylon's managed hook entries, with when it was asked and the modification times of the two files the answer is about; and whether the checkout's commit builds the same as the installed one. A result is one of three: `passed`, every case passed; `failed`, a case failed for a reason of its own, which is a real fault and is run again after six hours; `unreachable`, every case that did not pass got no answer from the provider's service (not signed in, at a usage limit, or offline), so nothing was tested, and it is run again after an hour. Each provider's result is read and retried by itself.
_Avoid_: Verified-version file
