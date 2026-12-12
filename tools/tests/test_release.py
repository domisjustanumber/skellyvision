"""The versions, change notes and releases of tools/release.py (decision 0001).

The tests of ``bump`` run bumpver and towncrier. They skip when the dev group does not have them.
"""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest
import release as rl

V = rl.Version.parse


@pytest.mark.parametrize(
    ("current", "kind", "pre", "final", "wanted"),
    [
        ("1.2.3", "patch", None, False, "1.2.4"),
        ("1.2.3", "minor", None, False, "1.3.0"),
        ("1.2.3", "major", None, False, "2.0.0"),
        ("1.2.3", "major", "alpha", False, "2.0.0-alpha.0"),
        ("0.4.2", "major", None, False, "0.5.0"),
        ("2.0.0-alpha.26", "patch", None, False, "2.0.0-alpha.27"),
        ("2.0.0-alpha.26", "major", None, False, "2.0.0-alpha.27"),
        ("2.0.0-alpha.26", None, "beta", False, "2.0.0-beta.0"),
        ("2.0.0-rc.1", None, None, True, "2.0.0"),
        ("1.3.0-alpha.2", "major", None, False, "2.0.0-alpha.0"),
        ("1.3.1-beta.0", "minor", None, False, "1.4.0-beta.0"),
        ("0.5.0-alpha.1", "major", None, False, "0.5.0-alpha.2"),
        ("0.5.1-alpha.1", "major", None, False, "0.6.0-alpha.0"),
    ],
)
def test_the_next_version_follows_the_largest_change_note(
    current: str, kind: str | None, pre: str | None, final: bool, wanted: str
) -> None:
    assert str(rl.next_version(V(current), kind, pre, final)) == wanted


@pytest.mark.parametrize(
    ("current", "kind", "pre", "final", "message"),
    [
        ("1.2.3", None, None, False, "no change note"),
        ("1.2.3", "patch", None, True, "already a final"),
        ("2.0.0-beta.1", None, "alpha", False, "past alpha"),
        ("1.2.3", "patch", "dev", False, "--pre must be"),
    ],
)
def test_the_next_version_refuses(current: str, kind: str | None, pre: str | None, final: bool, message: str) -> None:
    with pytest.raises(rl.ReleaseError, match=message):
        rl.next_version(V(current), kind, pre, final)


def test_only_semver_with_alpha_beta_and_rc_parses() -> None:
    assert V("2.0.0-alpha.26").pep440 == "2.0.0a26"
    assert V("1.0.0-rc.2").pep440 == "1.0.0rc2"
    for text in ("v1.2.3", "2025.10.1024-x", "1.2", "1.2.3-dev.1", "1.2.3-alpha"):
        with pytest.raises(rl.ReleaseError):
            V(text)
    assert V("2.0.0-rc.1").key < V("2.0.0").key < V("2.0.1-alpha.0").key


def git(root: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True, check=True).stdout


@pytest.fixture
def repo(tmp_path: Path) -> Path:
    git(tmp_path, "init", "-q", "-b", "main")
    git(tmp_path, "config", "user.email", "test@example.org")
    git(tmp_path, "config", "user.name", "Test")
    (tmp_path / "pkg").mkdir()
    (tmp_path / "pkg" / "__init__.py").write_text('__version__ = "1.2.3"\n', encoding="utf-8")
    (tmp_path / "pyproject.toml").write_text(
        '[project]\nname = "pkg"\nversion = "1.2.3"  # bumpver\n\n'
        '[tool.bumpver]\ncurrent_version = "1.2.3"\nversion_pattern = "MAJOR.MINOR.PATCH[-TAG.NUM]"\n'
        "commit = false\ntag = false\npush = false\n\n[tool.bumpver.file_patterns]\n"
        "\"pyproject.toml\" = ['current_version = \"{version}\"', 'version = \"{pep440_version}\"  # bumpver']\n"
        "\"pkg/__init__.py\" = ['__version__ = \"{version}\"']\n",
        encoding="utf-8",
    )
    tools = Path(rl.__file__).resolve().parent
    shutil.copy(tools.parent / "towncrier.toml", tmp_path / "towncrier.toml")
    (tmp_path / "CHANGELOG.md").write_text("# Changelog\n\n<!-- towncrier release notes start -->\n", encoding="utf-8")
    bumpver, towncrier = shutil.which("bumpver"), shutil.which("towncrier")
    lines = ['[versioning]', 'code_paths = ["pkg/"]']
    if bumpver and towncrier:
        lines += [f'bumpver = ["{Path(bumpver).as_posix()}"]', f'towncrier = ["{Path(towncrier).as_posix()}"]']
    (tmp_path / "kit.toml").write_text("\n".join(lines) + "\n", encoding="utf-8")
    git(tmp_path, "add", "-A")
    git(tmp_path, "commit", "-q", "-m", "Start.")
    return tmp_path


def test_check_passes_files_that_hold_the_version_and_reports_one_that_does_not(repo: Path) -> None:
    assert rl.check(repo)[0] == []
    (repo / "pkg" / "__init__.py").write_text('__version__ = "1.2.4"\n', encoding="utf-8")
    errors, _ = rl.check(repo)
    assert len(errors) == 1
    assert errors[0].startswith("pkg/__init__.py")


def test_check_reports_a_bad_note_name_and_a_wrong_tag(repo: Path) -> None:
    (repo / "changes").mkdir()
    (repo / "changes" / "fix.md").write_text("x\n", encoding="utf-8")
    (repo / "changes" / ".gitignore").write_text("", encoding="utf-8")
    errors, _ = rl.check(repo, tag="v1.2.4")
    assert [e.split(":")[0] for e in errors] == ["changes/fix.md", "tag v1.2.4"]
    assert rl.check(repo, tag="v1.2.3")[0] == ["changes/fix.md: a change note is named <name>.<major|minor|patch>.md"]


def test_a_branch_that_changes_shipped_code_needs_a_change_note(repo: Path) -> None:
    git(repo, "checkout", "-q", "-b", "work")
    (repo / "README.md").write_text("docs\n", encoding="utf-8")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Docs.")
    assert rl.check(repo, notes_base="main")[0] == [], "a path outside code_paths needs no note"
    (repo / "pkg" / "core.py").write_text("x = 1\n", encoding="utf-8")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Code.")
    assert "adds no change note" in rl.check(repo, notes_base="main")[0][0]
    rl.cmd_note(repo, "minor", "Add the core module.", None)
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Note.")
    assert rl.check(repo, notes_base="main")[0] == []


def test_a_repository_with_no_bumpver_config_is_not_adopted(tmp_path: Path) -> None:
    assert rl.check(tmp_path) == ([], ["versioning: not adopted (no bumpver config)"])


def test_note_refuses_a_second_note_of_the_same_name(repo: Path) -> None:
    assert rl.cmd_note(repo, "patch", "Fix the crash on close.", None) == ["wrote changes/+fix-the-crash-on-close.patch.md"]
    with pytest.raises(rl.ReleaseError, match="exists"):
        rl.cmd_note(repo, "patch", "Fix the crash on close.", None)


def test_publish_refuses_a_commit_with_no_tag_and_shows_one_atomic_push(repo: Path) -> None:
    with pytest.raises(rl.ReleaseError, match="not the commit of the tag v1.2.3"):
        rl.cmd_publish(repo, "kit.toml", yes=True, dry_run=True)
    git(repo, "tag", "-a", "v1.2.3", "-m", "Release v1.2.3.")
    shown = rl.cmd_publish(repo, "kit.toml", yes=False, dry_run=True)
    assert shown[-1] == "git push --atomic origin HEAD:refs/heads/main refs/tags/v1.2.3"
    git(repo, "checkout", "-q", "-b", "work")
    with pytest.raises(rl.ReleaseError, match="not a release branch"):
        rl.cmd_publish(repo, "kit.toml", yes=True, dry_run=True)


@pytest.mark.skipif(not (shutil.which("bumpver") and shutil.which("towncrier")), reason="bumpver and towncrier are not installed")
def test_bump_writes_the_files_and_the_changelog_commits_and_tags(repo: Path) -> None:
    rl.cmd_note(repo, "minor", "Add the export of C3D files.", None)
    rl.cmd_note(repo, "patch", "Fix a crash on close.", "42")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Notes.")
    assert rl.cmd_bump(repo, "kit.toml", "alpha", False, None, False)[0].startswith("bump: 1.2.3 -> 1.3.0-alpha.0")
    assert git(repo, "log", "-1", "--format=%s").strip() == "Release v1.3.0-alpha.0."
    assert git(repo, "tag", "--points-at", "HEAD").split() == ["v1.3.0-alpha.0"]
    assert (repo / "pkg" / "__init__.py").read_text(encoding="utf-8") == '__version__ = "1.3.0-alpha.0"\n'
    assert 'version = "1.3.0a0"  # bumpver' in (repo / "pyproject.toml").read_text(encoding="utf-8")
    changelog = (repo / "CHANGELOG.md").read_text(encoding="utf-8")
    assert "## 1.3.0-alpha.0" in changelog
    assert "Fix a crash on close. (#42)" in changelog
    assert git(repo, "status", "--porcelain") == ""
    assert rl.check(repo, tag="v1.3.0-alpha.0")[0] == []
