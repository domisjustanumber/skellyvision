"""Tests of tools/link_skills.py: the link .claude/skills -> .agents/skills."""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import link_skills  # noqa: E402


@pytest.fixture
def repo(tmp_path):
    (tmp_path / ".agents/skills/one").mkdir(parents=True)
    (tmp_path / ".agents/skills/one/SKILL.md").write_text("---\nname: one\n---\n", encoding="utf-8")
    return tmp_path


def test_the_tool_makes_the_link_and_a_second_run_changes_nothing(repo):
    assert link_skills.run(repo, check=False) == 0
    assert link_skills.is_link(repo / ".claude/skills")
    assert (repo / ".claude/skills/one/SKILL.md").read_text(encoding="utf-8").startswith("---")
    assert link_skills.run(repo, check=False) == 0
    assert link_skills.run(repo, check=True) == 0


def test_check_only_warns_when_the_link_is_missing(repo, capsys):
    assert link_skills.run(repo, check=True) == 0
    assert "warning" in capsys.readouterr().out
    assert not (repo / ".claude/skills").exists()


def test_a_real_skills_folder_is_refused(repo, capsys):
    (repo / ".claude/skills/two").mkdir(parents=True)
    assert link_skills.run(repo, check=True) == 1
    assert link_skills.run(repo, check=False) == 1
    assert "real folder" in capsys.readouterr().out


def test_a_link_to_another_folder_is_refused(repo, tmp_path_factory):
    other = tmp_path_factory.mktemp("other")
    (repo / ".claude").mkdir()
    (repo / ".claude/skills").symlink_to(other, target_is_directory=True)
    assert link_skills.run(repo, check=True) == 1


def test_a_repository_with_no_skills_folder_passes(tmp_path):
    assert link_skills.run(tmp_path, check=True) == 0
    assert not (tmp_path / ".claude").exists()
