#!/usr/bin/env python3
# script-purpose: tool (links .claude/skills to .agents/skills for Claude Code)
"""Make ``.claude/skills`` a link to ``.agents/skills`` (decision 0001).

Usage::

    python tools/link_skills.py [ROOT]            # make the link when it is missing
    python tools/link_skills.py --check [ROOT]    # refuse a real folder, warn when the link is missing

The skills of a repository are in ``.agents/skills/<name>/SKILL.md``, one copy only. Codex and
other agents read that folder. Claude Code reads ``.claude/skills``, so each clone has a link from
``.claude/skills`` to ``.agents/skills``. git does not track the link: ``.gitignore`` has the line
``/.claude/skills``, and each system makes its own link.

- On Linux and macOS the link is a symbolic link with the relative target ``../.agents/skills``.
- On Windows the link is a directory junction. A junction needs no administrator rights and no
  developer mode. The tool tries a symbolic link first and makes a junction when Windows refuses it.

The pre-commit hook runs the tool after each checkout and each merge, so that a new clone or a new
worktree gets the link. Run it once by hand after the first ``uv run pre-commit install``.

``--check`` exits 1 when ``.claude/skills`` is a real folder: a skill there is a second copy that
the other agents do not read. Move each skill to ``.agents/skills``, delete the folder, and run the
tool. ``--check`` only warns when the link is missing, because CI has no link. A link to another
target is refused in both modes: delete it and run the tool. Standard library only.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

SKILLS = Path(".agents/skills")
LINK = Path(".claude/skills")
TARGET = Path("../.agents/skills")


def is_link(path: Path) -> bool:
    """True for a symbolic link or a Windows directory junction."""
    return path.is_symlink() or (hasattr(path, "is_junction") and path.is_junction())


def points_to_skills(root: Path) -> bool:
    try:
        return (root / LINK).resolve(strict=True) == (root / SKILLS).resolve(strict=True)
    except OSError:
        return False


def make_link(root: Path) -> None:
    link = root / LINK
    link.parent.mkdir(exist_ok=True)
    try:
        link.symlink_to(TARGET, target_is_directory=True)
    except OSError:
        if os.name != "nt":
            raise
        # Windows refuses a symbolic link without developer mode. A junction needs an absolute target.
        out = subprocess.run(  # noqa: S603
            ["cmd", "/c", "mklink", "/J", str(link), str((root / SKILLS).resolve())],  # noqa: S607
            capture_output=True,
            text=True,
            check=False,
        )
        if out.returncode:
            raise OSError(out.stderr.strip() or out.stdout.strip()) from None


def run(root: Path, check: bool) -> int:
    link = root / LINK
    if not (root / SKILLS).is_dir():
        print(f"skills link: no {SKILLS.as_posix()} folder, nothing to link")
        return 0
    if is_link(link):
        if points_to_skills(root):
            return 0
        print(f"skills link: {LINK.as_posix()} is a link to another folder; delete it and run tools/link_skills.py")
        return 1
    if link.exists():
        print(
            f"skills link: {LINK.as_posix()} is a real folder; move each skill to {SKILLS.as_posix()},"
            " delete the folder and run tools/link_skills.py"
        )
        return 1
    if check:
        print(f"skills link: warning: no {LINK.as_posix()} link; Claude Code finds no skill until you run tools/link_skills.py")
        return 0
    try:
        make_link(root)
    except OSError as error:
        print(f"skills link: cannot make {LINK.as_posix()}: {error}")
        return 1
    print(f"skills link: made {LINK.as_posix()} -> {SKILLS.as_posix()}")
    return 0


def main(argv: list[str]) -> int:
    args = [a for a in argv if a != "--check"]
    if len(args) > 1 or any(a.startswith("-") for a in args):
        print(__doc__.split("\n\n")[1])
        return 2
    root = Path(args[0]) if args else Path.cwd()
    return run(root, "--check" in argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
