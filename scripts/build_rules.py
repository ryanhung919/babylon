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


def installed(pattern: str) -> list[Path]:
    """The homes `pattern` names that exist."""
    before, star, after = pattern.partition("/*")
    folder = Path(before).expanduser()
    found = [each / after.strip("/") for each in sorted(folder.glob("*"))] if star else [folder]
    return [home for home in found if home.is_dir()]


def ours(place: Path, target: str) -> bool:
    """Whether `place` itself links to these rules, in this checkout or where it was before."""
    if not place.is_symlink():
        return False
    link = place.parent / place.readlink()
    link = link.parent.resolve() / link.name
    return link.is_relative_to(CORE) or link.parts[-3:] == ("core", *Path(target).parts)


def link(place: Path, target: str) -> bool:
    try:
        if place.exists() and place.resolve() == CORE / target:
            return True
        if os.path.lexists(place) and not ours(place, target):
            print(f"Left alone, not a link to these rules: {place}. Move it, then run this again.")
            return False
        place.parent.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=place.parent) as staging:
            staged = Path(staging) / place.name
            staged.symlink_to(CORE / target)
            staged.replace(place)
    except OSError as error:
        print(f"Not linked: {place}: {error.strerror}")
        return False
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
    if taken := {"claude", "agents", "gemini"} & {agent.lower() for agent in agents}:
        parser.error(f"name the table otherwise, macOS ignores case: {', '.join(sorted(taken))}")

    expected = built_files(agents)
    for agent, table in agents.items():
        for home in table["homes"]:
            stars = Path(home).parts.count("*")
            if not home.startswith("~/") or stars > 1 or home.count("*") != stars:
                parser.error(f"{agent}: a home starts with ~/ and has at most one folder *: {home}")
        for target in table["links"].values():
            if CORE / target not in expected and not (CORE / target).is_file():
                parser.error(f"{agent} links to core/{target}, which is not there")
    orphans = sorted(set((CORE / "built").glob("*.md")) - set(expected))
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
        link(home / place, target)
        for table in agents.values()
        for pattern in table["homes"]
        for home in installed(pattern)
        for place, target in table["links"].items()
        if args.link
    ]
    return int(bool(orphans) or (args.check and bool(stale)) or not all(linked))


if __name__ == "__main__":
    raise SystemExit(main())
