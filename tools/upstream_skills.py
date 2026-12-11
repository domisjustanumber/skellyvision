#!/usr/bin/env python3
"""Keep each imported skill the same as its upstream text (decision 0001).

Usage::

    python tools/upstream_skills.py check [--root ROOT]
    python tools/upstream_skills.py update NAME [--root ROOT] [--tag TAG] [--min-age-days 14]

An imported skill is a skill that another repository writes. It is in ``.agents/skills/<name>/``, as
each other skill. Its ``UPSTREAM.toml`` makes it an imported skill. The table ``[upstream]`` gives
the git address of the source (``repo``), the folder of the skill in it (``path``), the release tag
(``tag``), the commit of that tag (``commit``) and the path of the licence file in it (``licence``).
The table ``[files]`` gives the SHA-256 of each file of the folder, also ``LICENSE``, the copy of the
licence file.

- ``check`` reads each ``UPSTREAM.toml``. It reports each file of the table whose SHA-256 is not the
  hash of the table, each missing file and each file of the folder that the table does not list.
  It exits 1 when it reports a file. Do not edit an imported skill by hand. Send a fix to its
  source, and take the fix with ``update``.
- ``update`` fetches the tags of the source. It takes ``--tag``, or else the newest release tag
  ``v<MAJOR>.<MINOR>.<PATCH>`` that is at least ``--min-age-days`` days old. The age of a tag is the
  date of its tag object, or of its commit for a tag with no tag object. When the files of the skill
  at that tag differ from the local files, it writes the files, ``LICENSE`` and ``UPSTREAM.toml``. It
  deletes a file that the source deleted. When the files are the same, it writes nothing. It prints
  ``changed <tag>`` or ``same <tag>``.

Standard library and the git CLI only.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

SKILLS = Path(".agents") / "skills"
CONFIG = "UPSTREAM.toml"
LICENCE_COPY = "LICENSE"
RELEASE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
HEADER = (
    "# The source of this imported skill (tools/upstream_skills.py).\n"
    "# Do not edit the files of this folder by hand. Send a fix to the source, then run\n"
    "# `python tools/upstream_skills.py update <name>`.\n"
)


class UpstreamError(Exception):
    """A failure. The message tells what to do."""


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def git(cwd: Path, *args: str) -> bytes:
    exe = shutil.which("git")
    if exe is None:
        raise UpstreamError("git is not on the PATH")
    out = subprocess.run([exe, "-C", str(cwd), *args], capture_output=True, check=False)  # noqa: S603
    if out.returncode != 0:
        raise UpstreamError(f"git {' '.join(args)}: {out.stderr.decode('utf-8', 'replace').strip()}")
    return out.stdout


def imported(root: Path) -> list[Path]:
    """The folder of each imported skill of the repository."""
    return sorted(p.parent for p in (root / SKILLS).glob(f"*/{CONFIG}"))


def read_config(folder: Path) -> dict:
    with (folder / CONFIG).open("rb") as file:
        config = tomllib.load(file)
    for key in ("repo", "path", "tag", "commit", "licence"):
        if not isinstance(config.get("upstream", {}).get(key), str):
            raise UpstreamError(f"{folder.name}/{CONFIG}: [upstream] has no {key}")
    if not isinstance(config.get("files"), dict) or not config["files"]:
        raise UpstreamError(f"{folder.name}/{CONFIG}: [files] is empty")
    return config


def check_folder(folder: Path) -> list[str]:
    """The errors of one imported skill."""
    config = read_config(folder)
    name = folder.name
    errors = []
    listed = config["files"]
    for path, digest in sorted(listed.items()):
        target = folder / path
        if not target.is_file():
            errors.append(f"{name}/{path}: missing. Run `python tools/upstream_skills.py update {name} --tag {config['upstream']['tag']}`.")
        elif sha256(target.read_bytes()) != digest:
            errors.append(f"{name}/{path}: not the upstream text of {config['upstream']['tag']}. Do not edit an imported skill by hand.")
    for target in sorted(folder.rglob("*")):
        relative = target.relative_to(folder).as_posix()
        if target.is_file() and relative != CONFIG and relative not in listed and "__pycache__" not in target.parts:
            errors.append(f"{name}/{relative}: not in {CONFIG}. An imported skill holds only the upstream files.")
    return errors


def check(root: Path) -> list[str]:
    errors = []
    for folder in imported(root):
        try:
            errors.extend(check_folder(folder))
        except (UpstreamError, tomllib.TOMLDecodeError) as error:
            errors.append(str(error))
    return errors


def release_key(tag: str) -> tuple[int, int, int]:
    match = RELEASE.match(tag)
    assert match
    return tuple(int(n) for n in match.groups())  # type: ignore[return-value]


def pick_tag(source: Path, min_age_days: float, now: float) -> str:
    """The newest release tag of the fetched source that is at least ``min_age_days`` old."""
    rows = git(source, "for-each-ref", "--format=%(refname:short) %(creatordate:unix)", "refs/tags").decode("utf-8")
    if not rows.strip():
        raise UpstreamError("the source has no tags, or git could not fetch them")
    limit = now - min_age_days * 86400
    tags = []
    for row in rows.splitlines():
        tag, _, date = row.partition(" ")
        if RELEASE.match(tag) and int(date) <= limit:
            tags.append(tag)
    if not tags:
        raise UpstreamError(f"no release tag v<MAJOR>.<MINOR>.<PATCH> is {min_age_days:g} days old or older")
    return max(tags, key=release_key)


def upstream_files(source: Path, commit: str, path: str, licence: str) -> dict[str, bytes]:
    """The files of the skill folder at a commit, and the licence as ``LICENSE``."""
    names = git(source, "ls-tree", "-r", "-z", "--name-only", commit, "--", path).decode("utf-8")
    files = {}
    for name in filter(None, names.split("\0")):
        relative = name.removeprefix(path.rstrip("/") + "/")
        files[relative] = git(source, "show", f"{commit}:{name}")
    if not files:
        raise UpstreamError(f"{commit[:12]}: no files in {path}")
    if LICENCE_COPY in files:
        raise UpstreamError(f"{path}/{LICENCE_COPY}: the folder has its own licence file; change the tool first")
    files[LICENCE_COPY] = git(source, "show", f"{commit}:{licence}")
    return files


def write_config(folder: Path, upstream: dict, files: dict[str, bytes]) -> None:
    lines = [HEADER, "[upstream]"]
    for key in ("repo", "path", "tag", "commit", "licence"):
        lines.append(f'{key} = "{upstream[key]}"')
    lines += ["", "[files]"]
    lines += [f'"{name}" = "{sha256(files[name])}"' for name in sorted(files)]
    (folder / CONFIG).write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def update(root: Path, name: str, tag: str | None, min_age_days: float, now: float | None = None) -> str:
    folder = root / SKILLS / name
    if not (folder / CONFIG).is_file():
        raise UpstreamError(f"{(SKILLS / name / CONFIG).as_posix()}: no such file")
    config = read_config(folder)
    upstream = dict(config["upstream"])
    with tempfile.TemporaryDirectory() as temporary:
        source = Path(temporary)
        git(source, "init", "-q", "--bare")
        git(source, "fetch", "-q", upstream["repo"], "+refs/tags/*:refs/tags/*")
        chosen = tag or pick_tag(source, min_age_days, time.time() if now is None else now)
        commit = git(source, "rev-parse", "--verify", chosen + "^" + "{commit}").decode("utf-8").strip()
        files = upstream_files(source, commit, upstream["path"], upstream["licence"])
    local = {p: (folder / p).read_bytes() for p in config["files"] if (folder / p).is_file()}
    if local == files and set(config["files"]) == set(files):
        return f"same {chosen}"
    for path in config["files"]:
        if path not in files and (folder / path).is_file():
            (folder / path).unlink()
    for path, data in files.items():
        target = folder / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    upstream.update(tag=chosen, commit=commit)
    write_config(folder, upstream, files)
    return f"changed {chosen}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("check", "update"))
    parser.add_argument("name", nargs="?", help="the folder name of the imported skill (update)")
    parser.add_argument("--root", default=".", help="the repository root")
    parser.add_argument("--tag", help="take this tag (update)")
    parser.add_argument("--min-age-days", type=float, default=14, help="the minimum age of a tag (update)")
    args = parser.parse_args(argv)
    root = Path(args.root)
    try:
        if args.command == "check":
            errors = check(root)
            for error in errors:
                print(error, file=sys.stderr)
            print(f"upstream skills: {len(imported(root))} imported, {len(errors)} errors")
            return 1 if errors else 0
        if not args.name:
            parser.error("update needs NAME")
        print(update(root, args.name, args.tag, args.min_age_days))
        return 0
    except UpstreamError as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
