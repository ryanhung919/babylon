# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///

"""Render Babylon's role catalog into native agent definitions."""

import argparse
import json
import re
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[1]
SOURCE = "docs/agents/roles.toml"
GENERATED = f"# Generated from {SOURCE} by scripts/sync_agents.py."
CLAUDE_MODELS = {"critical": "fable", "advanced": "opus", "routine": "sonnet"}
CODEX_MODELS = {
    "critical": "gpt-6.2-astra",
    "advanced": "gpt-6.2-astra",
    "routine": "gpt-6.2-sol",
}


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
    if role.get("review_only"):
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
            "assignment is missing or does not match.\n\n"
            + instructions
        )
    if role.get("review_only"):
        instructions += "\nLeave tracked files, the index and Git refs untouched.\n"

    fields = {
        "name": name,
        "description": description,
        "model": CODEX_MODELS[role["model_tier"]],
        "model_reasoning_effort": role["effort"],
    }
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
        if not all(
            isinstance(role.get(key), str) and role[key].strip()
            for key in ("description", "instructions")
        ):
            parser.error(f"{name} needs a description and instructions")
        if role.get("model_tier") not in tuple(CLAUDE_MODELS):
            parser.error(f"invalid model tier for {name}")
        if role.get("effort") not in ("low", "medium", "high", "xhigh"):
            parser.error(f"invalid effort for {name}")
        if not all(
            isinstance(role.get(key, False), bool)
            for key in ("isolated_worktree", "review_only")
        ):
            parser.error(f"{name} requires boolean values for isolation and review flags")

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
                parser.error(f"{path.relative_to(ROOT)} already contains a handwritten role")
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
    return int(bool(orphans) or (args.check and bool(updates)))


if __name__ == "__main__":
    raise SystemExit(main())
