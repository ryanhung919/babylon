# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///

"""Write the agent definitions of Claude Code and Codex from the role catalog."""

import argparse
import json
import re
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
SOURCE = "docs/agents/roles.toml"
GENERATED = f"# Generated from {SOURCE} by scripts/sync_agents.py."
CLAUDE_MODELS = {
    "critical": "opus",
    "advanced": "opus",
    "routine": "sonnet",
    "reading": "haiku",
}
CODEX_MODELS = {
    "critical": "gpt-6.3-astra",
    "advanced": "gpt-6.3-astra",
    "routine": "gpt-6.2-sol",
    "reading": "gpt-6-luna",
}
FLAGS = ("isolated_worktree", "review_only", "read_only")
KEYS = {"description", "instructions", "model_tier", "effort", "tools", *FLAGS}
# `Read`, `Agent(scout, reviewer)`, `mcp__server__*`: one name, on one line.
TOOL = re.compile(r"(mcp__[\w*-]+|[A-Za-z]\w*)(\([\w, -]+\))?")


def render_claude(name: str, role: dict) -> str:
    frontmatter = [
        "---",
        GENERATED,
        f"name: {name}",
        f"description: {json.dumps(role['description'], ensure_ascii=False)}",
        f"model: {CLAUDE_MODELS[role['model_tier']]}",
        f"effort: {role['effort']}",
    ]
    if role.get("isolated_worktree"):
        frontmatter.append("isolation: worktree")
    if role.get("read_only"):
        # It gets all it needs in its question, so it starts without the project's rules.
        frontmatter += ["tools: Bash, Read", "omitClaudeMd: true"]
    elif role.get("tools"):
        frontmatter.append(f"tools: {', '.join(role['tools'])}")
    elif role.get("review_only"):
        frontmatter.append("disallowedTools: Edit, Write, NotebookEdit")
    return "\n".join([*frontmatter, "---", "", role["instructions"]])


def toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")


def render_codex(name: str, role: dict) -> str:
    description = role["description"]
    instructions = role["instructions"]
    if role.get("isolated_worktree"):
        description += " Dispatch from the ticket's dedicated Git worktree."
        instructions = (
            "Before editing, verify the session is running in the assigned linked Git "
            "worktree and on the assigned ticket branch. Stop and report if either "
            "assignment is missing or does not match.\n\n" + instructions
        )
    if role.get("review_only"):
        instructions += "\nLeave tracked files, the index and Git refs untouched.\n"

    fields = {
        "name": name,
        "description": description,
        "model": CODEX_MODELS[role["model_tier"]],
        "model_reasoning_effort": role["effort"],
    }
    if role.get("read_only"):
        fields["sandbox_mode"] = "read-only"
    header = "\n".join(f"{key} = {toml_string(value)}" for key, value in fields.items())
    prompt = "\n".join(toml_string(line)[1:-1] for line in instructions.split("\n"))
    return f'{GENERATED}\n{header}\n\ndeveloper_instructions = """\n{prompt}"""\n'


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="report drift without writing")
    args = parser.parse_args()
    with (ROOT / SOURCE).open("rb") as source:
        roles = tomllib.load(source)

    if not roles:
        parser.error(f"{SOURCE} has no roles")
    for name, role in roles.items():
        if not re.fullmatch(r"[a-z][a-z0-9-]*", name):
            parser.error(f"invalid role name: {name!r}")
        if not isinstance(role, dict):
            parser.error(f"{name} must be a TOML table")
        if unknown := sorted(role.keys() - KEYS):
            parser.error(f"{name} has unknown settings: {', '.join(unknown)}")
        if not all(
            isinstance(role.get(key), str) and role[key].strip()
            for key in ("description", "instructions")
        ):
            parser.error(f"{name} needs a description and instructions")
        if role.get("model_tier") not in tuple(CLAUDE_MODELS):
            parser.error(f"invalid model tier for {name}")
        if role.get("effort") not in ("low", "medium", "high", "xhigh"):
            parser.error(f"invalid effort for {name}")
        if not all(isinstance(role.get(key, False), bool) for key in FLAGS):
            parser.error(f"{name}: {', '.join(FLAGS)} are true or false")
        if role.get("read_only") and "tools" in role:
            parser.error(f"{name}: a read_only role has its tools already")
        tools = role.get("tools", ["Read"])
        if (
            not isinstance(tools, list)
            or not tools
            or not all(isinstance(tool, str) and TOOL.fullmatch(tool) for tool in tools)
        ):
            parser.error(f"{name}: tools is a list of one or more tool names")
        if role.get("review_only") and {"Edit", "Write", "NotebookEdit"} & {
            tool.partition("(")[0] for tool in tools
        }:
            parser.error(f"{name}: a review_only role has no tool that edits")

    outputs = (
        (ROOT / ".claude/agents", ".md", render_claude),
        (ROOT / ".codex/agents", ".toml", render_codex),
    )
    updates = {}
    orphans = []
    for directory, extension, render in outputs:
        existing = {
            path: path.read_text(encoding="utf-8")
            for path in sorted(directory.glob(f"*{extension}"))
        }
        for name, role in sorted(roles.items()):
            path = directory / f"{name}{extension}"
            current = existing.pop(path, None)
            expected = render(name, role)
            if current == expected:
                continue
            if current is not None and GENERATED not in current.splitlines()[:2]:
                print(f"Left alone, not written by this script: {path.relative_to(ROOT)}")
                continue
            updates[path] = expected
        orphans.extend(
            path for path, content in existing.items() if GENERATED in content.splitlines()[:2]
        )

    for path in orphans:
        print(f"No catalog entry for {path.relative_to(ROOT)}. Remove the generated file.")
    for path, expected in updates.items():
        if args.check:
            print(f"Out of date: {path.relative_to(ROOT)}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            with TemporaryDirectory(dir=path.parent) as staging:
                staged = Path(staging) / path.name
                staged.write_text(expected, encoding="utf-8")
                staged.replace(path)
    if args.check and updates:
        print("Write them with scripts/sync_agents.py.")
    return int(bool(orphans) or (args.check and bool(updates)))


if __name__ == "__main__":
    raise SystemExit(main())
