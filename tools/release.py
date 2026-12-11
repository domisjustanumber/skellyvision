#!/usr/bin/env python3
"""Find, write, check and publish the version of this repository (decision 0001).

Usage::

    python tools/release.py next [--pre alpha|beta|rc] [--final]
    python tools/release.py note KIND TEXT [--name NAME]
    python tools/release.py bump [--pre alpha|beta|rc] [--final] [--set X.Y.Z] [--dry-run]
    python tools/release.py check [--tag TAG] [--notes BASE]
    python tools/release.py publish [--yes] [--dry-run]

Options before the command: ``--root DIR`` (default: the current directory) and ``--config NAME``
(default: ``kit.toml``), the file in DIR that holds the table ``[versioning]``.

The version is SemVer: ``MAJOR.MINOR.PATCH``, with the pre-release forms ``-alpha.N``, ``-beta.N``
and ``-rc.N`` only. The tag is ``<tag_prefix><version>``, for example ``v2.0.0-alpha.26``. Python
metadata holds the PEP 440 form of the same version (``2.0.0a26``). bumpver writes the version into
each file, and its config (``[tool.bumpver]`` of ``pyproject.toml``, or ``bumpver.toml``) lists the
files. towncrier writes the change notes of ``changes/`` into ``CHANGELOG.md``.

A change note is one file ``changes/<name>.<kind>.md``. ``<kind>`` is ``major`` (a change that
breaks a user or a caller), ``minor`` (a new feature) or ``patch`` (a fix). ``<name>`` is the issue
or PR number, or ``+`` and a short slug when there is none.

- ``next`` prints the current version, the change notes and the next version. The largest kind of
  note decides the step. At ``0.y.z``, a ``major`` note steps the minor. In a pre-release series, a
  note that needs a larger step than the series gives moves the series to the larger version.
- ``note`` writes a change note.
- ``bump`` needs a clean working tree. It runs towncrier and bumpver, runs ``check``, commits with
  the message ``Release <tag>.`` and makes the annotated tag. It does not push.
- ``check`` fails when a version file does not hold the current version, when a file in
  ``changes/`` has a bad name, when ``--tag`` is not the tag of the current version, or when the
  branch changes a path of ``code_paths`` since ``--notes BASE`` and adds no change note.
- ``publish`` shows the commit and the tag, asks, and then pushes both in one atomic push. Without a
  terminal it pushes only with ``--yes``. An agent gives ``--yes`` only after the user said yes.

The table ``[versioning]`` of ``kit.toml`` has these keys. Each comment gives the default::

    tag_prefix = "v"                      # The text before the version in a tag.
    remote = "origin"                     # The remote of publish.
    release_branches = ["main"]           # The branches that publish pushes. [] allows each branch.
    code_paths = []                       # The paths whose change needs a change note. [] checks none.
    bumpver = ["uv", "run", "bumpver"]    # The command that runs bumpver.
    towncrier = ["uv", "run", "towncrier"]  # The command that runs towncrier.

With no bumpver config, the repository has not adopted the versioning, and ``check`` passes.
Standard library and the git CLI only.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from kit_config import kit_values  # noqa: E402

KEYS = {
    "tag_prefix": "str",
    "remote": "str",
    "release_branches": "list[str]",
    "code_paths": "list[str]",
    "bumpver": "list[str]",
    "towncrier": "list[str]",
}
DEFAULTS = {
    "tag_prefix": "v",
    "remote": "origin",
    "release_branches": ["main"],
    "code_paths": [],
    "bumpver": ["uv", "run", "bumpver"],
    "towncrier": ["uv", "run", "towncrier"],
}
CHANGES = "changes"
KINDS = ("patch", "minor", "major")
STAGES = ("alpha", "beta", "rc")
PEP440 = {"alpha": "a", "beta": "b", "rc": "rc"}
SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$")
NOTE = re.compile(r"^(\+?[A-Za-z0-9][A-Za-z0-9_-]*)\.(major|minor|patch)(?:\.\d+)?\.md$")


class ReleaseError(Exception):
    """A refusal: the message says what to do."""


@dataclass(frozen=True)
class Version:
    major: int
    minor: int
    patch: int
    stage: str | None = None
    num: int = 0

    @classmethod
    def parse(cls, text: str) -> Version:
        match = SEMVER.match(text)
        if not match:
            raise ReleaseError(f"{text!r} is not a SemVer version of the form X.Y.Z or X.Y.Z-alpha|beta|rc.N")
        major, minor, patch, stage, num = match.groups()
        return cls(int(major), int(minor), int(patch), stage, int(num or 0))

    @property
    def key(self) -> tuple[int, ...]:
        """The SemVer order: a pre-release comes before its final version."""
        stage = (0, STAGES.index(self.stage), self.num) if self.stage else (1, 0, 0)
        return (self.major, self.minor, self.patch, *stage)

    @property
    def base(self) -> Version:
        return Version(self.major, self.minor, self.patch)

    def __str__(self) -> str:
        text = f"{self.major}.{self.minor}.{self.patch}"
        return f"{text}-{self.stage}.{self.num}" if self.stage else text

    @property
    def pep440(self) -> str:
        text = f"{self.major}.{self.minor}.{self.patch}"
        return f"{text}{PEP440[self.stage]}{self.num}" if self.stage else text

    def step(self, kind: str) -> Version:
        """The final version after this final version and a change of ``kind``."""
        if kind == "major" and self.major == 0:
            kind = "minor"
        if kind == "major":
            return Version(self.major + 1, 0, 0)
        if kind == "minor":
            return Version(self.major, self.minor + 1, 0)
        return Version(self.major, self.minor, self.patch + 1)

    def implied_kind(self) -> str:
        """The largest step that the base of this pre-release already holds."""
        if self.minor == 0 and self.patch == 0 and self.major > 0:
            return "major"
        return "minor" if self.patch == 0 else "patch"


def kind_rank(kind: str | None, zero: bool) -> int:
    if kind is None:
        return -1
    if zero and kind == "major":
        kind = "minor"
    return KINDS.index(kind)


def next_version(current: Version, kind: str | None, pre: str | None = None, final: bool = False) -> Version:
    """The next version after ``current``, for change notes whose largest kind is ``kind``."""
    if pre is not None and pre not in STAGES:
        raise ReleaseError(f"--pre must be one of {', '.join(STAGES)}")
    if final and pre:
        raise ReleaseError("give --pre or --final, not both")
    zero = current.major == 0
    if current.stage is None:
        if final:
            raise ReleaseError(f"{current} is already a final version; give --pre, or add a change note")
        if kind is None:
            raise ReleaseError("there is no change note in changes/; add one with `release.py note`")
        base = current.step(kind)
        return Version(base.major, base.minor, base.patch, pre, 0) if pre else base
    base = current.base
    if kind is not None and kind_rank(kind, zero) > kind_rank(current.implied_kind(), zero):
        base = base.step(kind)
        if final:
            return base
        return Version(base.major, base.minor, base.patch, pre or current.stage, 0)
    if final:
        return base
    if pre is None or pre == current.stage:
        return Version(base.major, base.minor, base.patch, current.stage, current.num + 1)
    if STAGES.index(pre) < STAGES.index(current.stage):
        raise ReleaseError(f"{current} is past {pre}; a series goes alpha, beta, rc, final")
    return Version(base.major, base.minor, base.patch, pre, 0)


# --- The repository ---------------------------------------------------------------------------


def git(root: Path, *args: str, check: bool = True) -> str:
    exe = shutil.which("git")
    if exe is None:
        raise ReleaseError("git is not on the PATH")
    out = subprocess.run([exe, "-C", str(root), *args], capture_output=True, text=True, check=False)  # noqa: S603
    if check and out.returncode != 0:
        raise ReleaseError(f"git {' '.join(args)}: {out.stderr.strip()}")
    return out.stdout.strip() if out.returncode == 0 else ""


def run(root: Path, command: list[str]) -> None:
    out = subprocess.run(command, cwd=root, capture_output=True, text=True, check=False)  # noqa: S603
    if out.returncode != 0:
        raise ReleaseError(f"{' '.join(command)} failed:\n{out.stdout}{out.stderr}".rstrip())


def settings(root: Path, config: str) -> dict:
    values = dict(DEFAULTS)
    values.update(kit_values(root, "versioning", KEYS, name=config))
    return values


@dataclass(frozen=True)
class Bumpver:
    path: Path
    current: str
    pattern: str
    files: dict[str, list[str]]

    @property
    def prefix(self) -> str:
        """The text that the bumpver pattern puts before MAJOR, for example ``v``."""
        return self.pattern.split("MAJOR", 1)[0]

    @property
    def version(self) -> Version:
        if not self.current.startswith(self.prefix):
            raise ReleaseError(f"{self.path.name}: current_version {self.current!r} does not match {self.pattern!r}")
        return Version.parse(self.current[len(self.prefix) :])


def bumpver_config(root: Path) -> Bumpver | None:
    """The bumpver config of ``root``: ``bumpver.toml``, else ``[tool.bumpver]`` of ``pyproject.toml``."""
    for name, keys in (("bumpver.toml", ("bumpver",)), ("pyproject.toml", ("tool", "bumpver"))):
        path = root / name
        if not path.is_file():
            continue
        data: object = tomllib.loads(path.read_text(encoding="utf-8"))
        for key in keys:
            data = data.get(key) if isinstance(data, dict) else None
        if isinstance(data, dict):
            files = data.get("file_patterns", {})
            if not isinstance(files, dict) or not all(isinstance(v, list) for v in files.values()):
                raise ReleaseError(f"{name}: file_patterns must map each file to a list of patterns")
            return Bumpver(path, str(data.get("current_version", "")), str(data.get("version_pattern", "")), files)
    return None


def render(pattern: str, version: Version, current: str, version_pattern: str) -> str:
    """A bumpver file pattern with the current version filled in."""
    text = pattern.replace("{version}", current).replace("{pep440_version}", version.pep440)
    if "{" in text:
        raise ReleaseError(f"pattern {pattern!r}: only " + "{version} and {pep440_version} are checked")
    if any(token in text for token in ("MAJOR", "MINOR", "PATCH")):
        if version_pattern not in text:
            raise ReleaseError(f"pattern {pattern!r}: use " + "{version} in place of the version pattern")
        text = text.replace(version_pattern, current)
    return text


def note_files(root: Path) -> tuple[dict[str, str], list[str]]:
    """The change notes of ``changes/`` (file name to kind) and the files with a bad name."""
    notes, bad = {}, []
    folder = root / CHANGES
    if folder.is_dir():
        for path in sorted(folder.iterdir()):
            if path.name.startswith("."):
                continue
            match = NOTE.match(path.name)
            if match and path.is_file():
                notes[path.name] = match.group(2)
            else:
                bad.append(f"{CHANGES}/{path.name}")
    return notes, bad


def largest(kinds: list[str]) -> str | None:
    return max(kinds, key=KINDS.index) if kinds else None


def check(root: Path, config: str = "kit.toml", tag: str | None = None, notes_base: str | None = None) -> tuple[list[str], list[str]]:
    """The errors and the notes of the version check."""
    bv = bumpver_config(root)
    if bv is None:
        return [], ["versioning: not adopted (no bumpver config)"]
    values = settings(root, config)
    errors: list[str] = []
    version = bv.version
    for name, patterns in bv.files.items():
        paths = sorted(root.glob(name)) if any(c in name for c in "*?[") else [root / name]
        if not paths or not all(p.is_file() for p in paths):
            errors.append(f"{name}: no such file, but bumpver lists it")
            continue
        for path in paths:
            text = path.read_text(encoding="utf-8")
            for pattern in patterns:
                wanted = render(pattern, version, bv.current, bv.pattern)
                if wanted not in text:
                    errors.append(f"{path.relative_to(root).as_posix()}: no {wanted!r}; run `release.py bump` or fix the file")
    _, bad = note_files(root)
    errors += [f"{path}: a change note is named <name>.<major|minor|patch>.md" for path in bad]
    if tag is not None and tag != values["tag_prefix"] + str(version):
        errors.append(f"tag {tag}: the files hold {version}, so the tag must be {values['tag_prefix']}{version}")
    if notes_base is not None:
        errors += missing_note(root, values["code_paths"], notes_base)
    return errors, [f"versioning: {version} checked in {len(bv.files)} files"]


def missing_note(root: Path, code_paths: list[str], base: str) -> list[str]:
    if not code_paths:
        return []
    top = Path(git(root, "rev-parse", "--show-toplevel"))
    prefix = root.resolve().relative_to(top.resolve()).as_posix()
    prefix = "" if prefix == "." else prefix + "/"
    changed = git(root, "diff", "--name-only", "--no-renames", f"{base}...HEAD").splitlines()
    added = git(root, "diff", "--name-only", "--diff-filter=A", f"{base}...HEAD").splitlines()
    local = [p[len(prefix) :] for p in changed if p.startswith(prefix)]
    code = [p for p in local if any(p == c.rstrip("/") or p.startswith(c.rstrip("/") + "/") for c in code_paths)]
    note_added = any(NOTE.match(Path(p).name) for p in added if p.startswith(prefix + CHANGES + "/"))
    if code and not note_added:
        return [
            f"this branch changes {len(code)} shipped files since {base} (first: {code[0]}), but adds no change"
            " note; add one with `release.py note`, or label the PR no-change-note"
        ]
    return []


def plan(root: Path, pre: str | None, final: bool, given: str | None) -> tuple[Bumpver, Version, Version, dict[str, str]]:
    bv = bumpver_config(root)
    if bv is None:
        raise ReleaseError("no bumpver config: add [tool.bumpver] to pyproject.toml, or a bumpver.toml")
    current = bv.version
    notes, bad = note_files(root)
    if bad:
        raise ReleaseError(f"bad change note names: {', '.join(bad)}")
    new = Version.parse(given) if given else next_version(current, largest(list(notes.values())), pre, final)
    if new.key <= current.key:
        raise ReleaseError(f"{new} does not come after {current}")
    return bv, current, new, notes


def cmd_next(root: Path, config: str, pre: str | None, final: bool) -> list[str]:
    bv, current, new, notes = plan(root, pre, final, None)
    prefix = settings(root, config)["tag_prefix"]
    lines = [f"current: {current} (tag {prefix}{current})"]
    lines += [f"note: {CHANGES}/{name} ({kind})" for name, kind in notes.items()] or ["note: none"]
    lines.append(f"next: {new} (tag {prefix}{new}, Python {new.pep440})")
    return lines


def cmd_note(root: Path, kind: str, text: str, name: str | None) -> list[str]:
    if kind not in KINDS:
        raise ReleaseError(f"KIND must be one of {', '.join(KINDS)}")
    if not text.strip():
        raise ReleaseError("the note needs text: one or two sentences for the user of the release")
    if name is None:
        words = re.findall(r"[A-Za-z0-9]+", text.lower())[:6]
        name = "+" + "-".join(words)
    path = root / CHANGES / f"{name}.{kind}.md"
    if not NOTE.match(path.name):
        raise ReleaseError(f"{path.name}: the name is an issue or PR number, or + and a slug")
    if path.exists():
        raise ReleaseError(f"{CHANGES}/{path.name} exists; give --name")
    path.parent.mkdir(exist_ok=True)
    path.write_text(text.strip() + "\n", encoding="utf-8")
    return [f"wrote {CHANGES}/{path.name}"]


def cmd_bump(root: Path, config: str, pre: str | None, final: bool, given: str | None, dry_run: bool) -> list[str]:
    values = settings(root, config)
    bv, current, new, _ = plan(root, pre, final, given)
    tag = values["tag_prefix"] + str(new)
    steps = [
        [*values["towncrier"], "build", "--yes", "--version", str(new)],
        [*values["bumpver"], "update", "--set-version", bv.prefix + str(new), "--no-commit", "--no-tag-commit", "--no-push"],
    ]
    if dry_run:
        return [f"bump: {current} -> {new}, tag {tag}", *(" ".join(s) for s in steps), f"git commit -m 'Release {tag}.'", f"git tag -a {tag}"]
    if git(root, "status", "--porcelain", "--", "."):
        raise ReleaseError("the working tree has changes; commit or stash them first")
    if git(root, "rev-parse", "--verify", "--quiet", f"refs/tags/{tag}", check=False):
        raise ReleaseError(f"the tag {tag} exists")
    for step in steps:
        run(root, step)
    git(root, "add", "--update", "--", ".")
    errors, _ = check(root, config)
    if errors:
        raise ReleaseError("after the bump, check fails; the files are changed but not committed:\n" + "\n".join(errors))
    git(root, "commit", "--quiet", "-m", f"Release {tag}.")
    git(root, "tag", "-a", tag, "-m", f"Release {tag}.")
    return [f"bump: {current} -> {new}; committed and tagged {tag}. Nothing is pushed: run `release.py publish`."]


def cmd_publish(root: Path, config: str, yes: bool, dry_run: bool) -> list[str]:
    values = settings(root, config)
    bv = bumpver_config(root)
    if bv is None:
        raise ReleaseError("no bumpver config")
    tag = values["tag_prefix"] + str(bv.version)
    head = git(root, "rev-parse", "HEAD")
    if git(root, "rev-parse", "--verify", "--quiet", "refs/tags/" + tag + "^{commit}", check=False) != head:
        raise ReleaseError(f"HEAD is not the commit of the tag {tag}; run `release.py bump` first")
    if git(root, "status", "--porcelain"):
        raise ReleaseError("the working tree has changes; commit or stash them first")
    branch = git(root, "branch", "--show-current")
    if not branch:
        raise ReleaseError("HEAD is not on a branch")
    if values["release_branches"] and branch not in values["release_branches"]:
        raise ReleaseError(f"{branch} is not a release branch ({', '.join(values['release_branches'])})")
    remote = values["remote"]
    command = ["git", "push", "--atomic", remote, f"HEAD:refs/heads/{branch}", f"refs/tags/{tag}"]
    shown = [f"publish: {git(root, 'log', '-1', '--format=%h %s')}", f"tag: {tag}", f"to: {remote} {branch}", " ".join(command)]
    if dry_run:
        return shown
    print("\n".join(shown))
    if not yes:
        if not sys.stdin.isatty():
            raise ReleaseError("no terminal to ask; give --yes once the user said yes to this push")
        if input("Push this commit and tag? [y/N] ").strip().lower() not in ("y", "yes"):
            return ["publish: not pushed"]
    git(root, *command[1:])
    return [f"publish: pushed {tag} and {branch} to {remote}"]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(prog="release.py", description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", type=Path, default=Path())
    parser.add_argument("--config", default="kit.toml")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("next", "bump"):
        sub = commands.add_parser(name)
        sub.add_argument("--pre", choices=STAGES)
        sub.add_argument("--final", action="store_true")
        if name == "bump":
            sub.add_argument("--set", dest="given")
            sub.add_argument("--dry-run", action="store_true")
    note = commands.add_parser("note")
    note.add_argument("kind", choices=KINDS)
    note.add_argument("text")
    note.add_argument("--name")
    chk = commands.add_parser("check")
    chk.add_argument("--tag")
    chk.add_argument("--notes", dest="notes_base")
    pub = commands.add_parser("publish")
    pub.add_argument("--yes", action="store_true")
    pub.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)
    root = args.root
    try:
        if args.command == "next":
            lines = cmd_next(root, args.config, args.pre, args.final)
        elif args.command == "note":
            lines = cmd_note(root, args.kind, args.text, args.name)
        elif args.command == "bump":
            lines = cmd_bump(root, args.config, args.pre, args.final, args.given, args.dry_run)
        elif args.command == "publish":
            lines = cmd_publish(root, args.config, args.yes, args.dry_run)
        else:
            errors, notes = check(root, args.config, args.tag, args.notes_base)
            print("\n".join(errors + notes))
            return 1 if errors else 0
    except ReleaseError as error:
        print(f"release.py: {error}", file=sys.stderr)
        return 1
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
