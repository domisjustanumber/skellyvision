#!/usr/bin/env python3
# script-purpose: tool (moves the chat history of coding agents to a new checkout folder)
"""Point the chat history of Claude Code and Codex at a folder that moved (decision 0001).

Usage::

    python tools/move_agent_history.py OLD NEW            # show what would change; change nothing
    python tools/move_agent_history.py OLD NEW --write    # make a backup, then change the history

OLD and NEW are the old and the new absolute path of a checkout or a worktree, for example after
``git worktree move`` or ``poe organize``. Each path under OLD becomes the same path under NEW.

The agents find the history of a folder by its absolute path:

- **Claude Code.** ``~/.claude/projects/<folder>/`` holds the sessions (``*.jsonl``) of one
  working folder. ``<folder>`` is the absolute path with each character that is not a letter, a
  digit or ``-`` changed to ``-``. Each session line has the field ``cwd``. ``~/.claude.json``
  keeps the settings of each folder in ``projects``, keyed by the absolute path.
- **Codex.** ``~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`` holds the sessions of all folders. The
  ``session_meta`` line has the field ``cwd``. ``codex resume`` shows the sessions of the current
  folder, so a session with the old ``cwd`` does not show in the new folder.

``--write`` first copies each file and folder that it changes to
``~/.agent-history-backup/<time>/``, with its path under the home folder. Then it changes each
``cwd`` value under OLD to the value under NEW, moves each Claude Code session folder to the name of
NEW, and moves the keys of ``projects`` in ``~/.claude.json``. It changes no other value. A target
that already exists is not overwritten: the tool moves each session file that is not there yet,
and reports the others. Close the agents before ``--write``. ``--home DIR`` gives another home
folder, for tests. Standard library only.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import shutil
import sys
from pathlib import Path, PurePath


def encode(path: str) -> str:
    """The Claude Code folder name of a working folder."""
    return re.sub(r"[^A-Za-z0-9-]", "-", path)


def moved(value: object, old: str, new: str) -> str | None:
    """The path under NEW for a path under OLD, else None."""
    if not isinstance(value, str):
        return None
    for sep in ("/", "\\"):
        if value == old:
            return new
        if value.startswith(old.rstrip(sep) + sep):
            return new.rstrip(sep) + sep + value[len(old.rstrip(sep)) + 1 :]
    return None


def change_cwd(data: object, old: str, new: str) -> bool:
    """Change each ``cwd`` value under OLD in place. Return True when one changed."""
    changed = False
    if isinstance(data, dict):
        for key, value in data.items():
            target = moved(value, old, new) if key == "cwd" else None
            if target is not None:
                data[key] = target
                changed = True
            elif isinstance(value, (dict, list)):
                changed |= change_cwd(value, old, new)
    elif isinstance(data, list):
        for item in data:
            changed |= change_cwd(item, old, new)
    return changed


def new_session_text(path: Path, old: str, new: str) -> tuple[str | None, set[str]]:
    """The new text of a JSON Lines file, or None when no line changes, and each new ``cwd``."""
    lines, changed, cwds = [], False, set()
    for line in path.read_text(encoding="utf-8").splitlines(keepends=True):
        body = line.rstrip("\r\n")
        try:
            data = json.loads(body) if body.strip() else None
        except json.JSONDecodeError:
            data = None
        if data is not None and change_cwd(data, old, new):
            changed = True
            line = json.dumps(data, ensure_ascii=False, separators=(",", ":")) + line[len(body) :]
            cwds |= {v for v in find_cwds(data)}
        lines.append(line)
    return ("".join(lines) if changed else None), cwds


def find_cwds(data: object) -> list[str]:
    if isinstance(data, dict):
        found = [v for k, v in data.items() if k == "cwd" and isinstance(v, str)]
        return found + [c for v in data.values() for c in find_cwds(v)]
    if isinstance(data, list):
        return [c for v in data for c in find_cwds(v)]
    return []


class Plan:
    def __init__(self, home: Path) -> None:
        self.home = home
        self.texts: dict[Path, str] = {}  # file -> new text
        self.moves: list[tuple[Path, Path]] = []  # session folder or file -> target
        self.notes: list[str] = []

    def touched(self) -> list[Path]:
        return sorted(set(self.texts) | {source for source, _ in self.moves})


def plan(home: Path, old: str, new: str) -> Plan:
    result = Plan(home)
    projects = home / ".claude" / "projects"
    for folder in sorted(p for p in projects.iterdir() if p.is_dir()) if projects.is_dir() else []:
        targets = set()
        for session in sorted(folder.glob("*.jsonl")):
            text, cwds = new_session_text(session, old, new)
            if text is not None:
                result.texts[session] = text
                targets |= cwds
        if len(targets) > 1:
            result.notes.append(f"{folder.name}: its sessions name more than one folder; it stays")
        elif targets:
            target = projects / encode(targets.pop())
            if target != folder:
                result.moves.append((folder, target))
    sessions = home / ".codex" / "sessions"
    for rollout in sorted(sessions.rglob("rollout-*.jsonl")) if sessions.is_dir() else []:
        text, _ = new_session_text(rollout, old, new)
        if text is not None:
            result.texts[rollout] = text
    config = home / ".claude.json"
    if config.is_file():
        data = json.loads(config.read_text(encoding="utf-8"))
        folders = data.get("projects")
        if isinstance(folders, dict):
            renamed = {}
            for key, value in folders.items():
                target = moved(key, old, new)
                if target is None:
                    renamed[key] = value
                elif target in folders:
                    renamed[key] = value
                    result.notes.append(f"~/.claude.json: {target} already has settings; {key} stays")
                else:
                    renamed[target] = value
            if list(renamed) != list(folders):
                data["projects"] = renamed
                result.texts[config] = json.dumps(data, ensure_ascii=False, indent=2) + "\n"
    return result


def backup(home: Path, paths: list[Path]) -> Path:
    folder = home / ".agent-history-backup" / dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    for path in paths:
        target = folder / path.relative_to(home)
        target.parent.mkdir(parents=True, exist_ok=True)
        if path.is_dir():
            shutil.copytree(path, target)
        else:
            shutil.copy2(path, target)
    return folder


def write(result: Plan) -> None:
    for path, text in result.texts.items():
        path.write_text(text, encoding="utf-8", newline="")
    for source, target in result.moves:
        if not target.exists():
            source.rename(target)
            continue
        for item in sorted(source.iterdir()):
            if (target / item.name).exists():
                result.notes.append(f"{target.name}/{item.name} already exists; {source.name}/{item.name} stays")
            else:
                item.rename(target / item.name)
        if not any(source.iterdir()):
            source.rmdir()


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("old", help="the old absolute path of the folder")
    parser.add_argument("new", help="the new absolute path of the folder")
    parser.add_argument("--write", action="store_true", help="make a backup, then change the history")
    parser.add_argument("--home", type=Path, default=Path.home())
    args = parser.parse_args(argv)
    if not (PurePath(args.old).is_absolute() and PurePath(args.new).is_absolute()):
        print("agent history: give two absolute paths")
        return 2
    old, new = args.old.rstrip("/\\") or args.old, args.new.rstrip("/\\") or args.new
    result = plan(args.home, old, new)
    home = args.home
    for path in sorted(result.texts):
        print(f"change cwd: ~/{path.relative_to(home).as_posix()}")
    for source, target in result.moves:
        print(f"move: ~/{source.relative_to(home).as_posix()} -> ~/{target.relative_to(home).as_posix()}")
    if not result.texts and not result.moves:
        print(f"agent history: nothing names {old}")
    elif not args.write:
        print("agent history: nothing changed; give --write to make a backup and change the history")
    else:
        saved = backup(home, result.touched())
        write(result)
        print(f"agent history: changed; the backup is in ~/{saved.relative_to(home).as_posix()}")
    if result.notes:
        print("\n".join(result.notes))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
