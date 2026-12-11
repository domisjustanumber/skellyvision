"""Tests of tools/move_agent_history.py, with a home folder in a temporary folder."""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import move_agent_history as mah  # noqa: E402

OLD = "/work/camera"
NEW = "/work/repos/camera"


def lines(*items):
    return "".join(json.dumps(i) + "\n" for i in items)


def make_home(home: Path) -> None:
    claude = home / ".claude" / "projects" / mah.encode(OLD)
    claude.mkdir(parents=True)
    (claude / "a.jsonl").write_text(lines({"type": "user", "cwd": OLD, "text": OLD}, {"type": "x"}), encoding="utf-8")
    other = home / ".claude" / "projects" / mah.encode("/work/other")
    other.mkdir(parents=True)
    (other / "b.jsonl").write_text(lines({"cwd": "/work/other"}), encoding="utf-8")
    sub = home / ".claude" / "projects" / mah.encode(OLD + "/ui")
    sub.mkdir(parents=True)
    (sub / "c.jsonl").write_text(lines({"cwd": OLD + "/ui"}), encoding="utf-8")
    codex = home / ".codex" / "sessions" / "2026" / "12" / "11"
    codex.mkdir(parents=True)
    (codex / "rollout-1.jsonl").write_text(lines({"type": "session_meta", "payload": {"cwd": OLD}}, {"type": "msg"}), encoding="utf-8")
    (codex / "rollout-2.jsonl").write_text(lines({"type": "session_meta", "payload": {"cwd": OLD + "-x"}}), encoding="utf-8")
    (home / ".claude.json").write_text(json.dumps({"projects": {OLD: {"history": [1]}, "/work/other": {}}}), encoding="utf-8")


def test_the_default_run_changes_nothing(tmp_path):
    make_home(tmp_path)
    before = {p: p.read_bytes() for p in tmp_path.rglob("*") if p.is_file()}
    assert mah.main([OLD, NEW, "--home", str(tmp_path)]) == 0
    assert {p: p.read_bytes() for p in tmp_path.rglob("*") if p.is_file()} == before


def test_write_moves_the_history_and_keeps_a_backup(tmp_path):
    make_home(tmp_path)
    assert mah.main([OLD, NEW, "--home", str(tmp_path), "--write"]) == 0
    projects = tmp_path / ".claude" / "projects"
    session = projects / mah.encode(NEW) / "a.jsonl"
    first = json.loads(session.read_text(encoding="utf-8").splitlines()[0])
    assert first["cwd"] == NEW
    assert first["text"] == OLD  # Only cwd values change.
    assert not (projects / mah.encode(OLD)).exists()
    assert json.loads((projects / mah.encode(NEW + "/ui") / "c.jsonl").read_text(encoding="utf-8"))["cwd"] == NEW + "/ui"
    assert json.loads((projects / mah.encode("/work/other") / "b.jsonl").read_text(encoding="utf-8"))["cwd"] == "/work/other"
    codex = tmp_path / ".codex" / "sessions" / "2026" / "12" / "11"
    assert json.loads((codex / "rollout-1.jsonl").read_text(encoding="utf-8").splitlines()[0])["payload"]["cwd"] == NEW
    assert json.loads((codex / "rollout-2.jsonl").read_text(encoding="utf-8"))["payload"]["cwd"] == OLD + "-x"
    settings = json.loads((tmp_path / ".claude.json").read_text(encoding="utf-8"))["projects"]
    assert settings == {NEW: {"history": [1]}, "/work/other": {}}
    backups = list((tmp_path / ".agent-history-backup").iterdir())
    assert len(backups) == 1
    saved = backups[0] / ".claude" / "projects" / mah.encode(OLD) / "a.jsonl"
    assert json.loads(saved.read_text(encoding="utf-8").splitlines()[0])["cwd"] == OLD
    assert (backups[0] / ".claude.json").is_file()


def test_a_session_file_that_is_already_at_the_target_stays(tmp_path, capsys):
    make_home(tmp_path)
    target = tmp_path / ".claude" / "projects" / mah.encode(NEW)
    target.mkdir(parents=True)
    (target / "a.jsonl").write_text(lines({"cwd": NEW}), encoding="utf-8")
    assert mah.main([OLD, NEW, "--home", str(tmp_path), "--write"]) == 0
    assert "already exists" in capsys.readouterr().out
    assert json.loads((target / "a.jsonl").read_text(encoding="utf-8"))["cwd"] == NEW


def test_a_windows_path_moves_with_its_separator():
    assert mah.moved("C:\\work\\cam\\ui", "C:\\work\\cam", "C:\\work\\repos\\cam") == "C:\\work\\repos\\cam\\ui"
    assert mah.encode("C:\\work\\cam") == "C--work-cam"
    assert mah.moved("C:\\work\\camera", "C:\\work\\cam", "D:\\x") is None


def test_relative_paths_are_refused(tmp_path):
    assert mah.main(["old", "new", "--home", str(tmp_path)]) == 2
