# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///

"""Write each agent's global rules from core/agents.toml, and link them into its home."""

import argparse
import os
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
CORE = ROOT / "core"
NOTE = (
    "<!-- Built from core/agents.toml. Edit core/BABYLON.md or core/parts/, "
    "then run `just rules`. -->"
)


def built_files(agents: dict) -> dict[Path, str]:
    return {
        CORE / "built" / f"{agent}.md": "\n\n".join(
            [NOTE, *((CORE / name).read_text(encoding="utf-8").strip() for name in table["from"])]
        )
        + "\n"
        for agent, table in agents.items()
    }


def places(pattern: str) -> list[Path]:
    """The paths a link's pattern names, in folders that exist."""
    before, star, after = pattern.partition("*/")
    folder = Path(before).expanduser()
    found = sorted(folder.glob(f"*/{after.rpartition('/')[0]}")) if star else [folder.parent]
    return [parent / Path(pattern).name for parent in found if parent.is_dir()]


def link(place: Path, target: Path) -> bool:
    if place.exists() and place.resolve() == target:
        return True
    # Only a link into this folder is this script's to change.
    if os.path.lexists(place) and not (
        place.is_symlink() and place.resolve().is_relative_to(CORE)
    ):
        print(f"Left alone, not a link to these rules: {place}. Move it away, then run this again.")
        return False
    with TemporaryDirectory(dir=place.parent) as staging:
        staged = Path(staging) / place.name
        staged.symlink_to(target)
        staged.replace(place)
    print(f"Linked {place}")
    return True


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    only = parser.add_mutually_exclusive_group()
    only.add_argument("--check", action="store_true", help="report drift without writing")
    only.add_argument("--link", action="store_true", help="also link the files into place")
    args = parser.parse_args()
    if args.link and not (ROOT / ".git").is_dir():
        parser.error("link from the main checkout: a worktree's files go when it does")
    agents = tomllib.loads((CORE / "agents.toml").read_text(encoding="utf-8"))
    if taken := {"claude", "agents"} & {agent.lower() for agent in agents}:
        parser.error(f"name the table otherwise, macOS ignores case: {', '.join(sorted(taken))}")

    expected = built_files(agents)
    orphans = sorted(set((CORE / "built").glob("*")) - set(expected))
    for path in orphans:
        print(f"No agent in core/agents.toml for {path.relative_to(ROOT)}. Remove it.")
    stale = [
        path
        for path, text in expected.items()
        if not path.is_file() or path.read_text(encoding="utf-8") != text
    ]
    for path in stale:
        if args.check:
            print(f"Out of date: {path.relative_to(ROOT)}. Run `just rules`.")
        else:
            path.parent.mkdir(exist_ok=True)
            with TemporaryDirectory(dir=CORE) as staging:
                staged = Path(staging) / path.name
                staged.write_text(expected[path], encoding="utf-8")
                staged.replace(path)
    linked = [
        link(place, CORE / target)
        for table in agents.values()
        for pattern, target in table.get("links", {}).items()
        for place in places(pattern)
        if args.link
    ]
    return int(bool(orphans) or (args.check and bool(stale)) or not all(linked))


if __name__ == "__main__":
    raise SystemExit(main())
