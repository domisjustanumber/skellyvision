"""The tool that makes the two levels of signing keys. Each test makes throwaway keys with OpenSSL."""

from __future__ import annotations

import subprocess
from pathlib import Path

import build_aura_image as bai
import make_signing_keys as msk
import pytest

ROOT = Path(msk.__file__).resolve().parents[1]


def test_a_new_signing_key_keeps_the_root(tmp_path: Path) -> None:
    first, second, other = tmp_path / "first", tmp_path / "second", tmp_path / "other"
    assert msk.main([str(first)]) == 0
    second.mkdir()
    (second / "root-private.pem").write_bytes((first / "root-private.pem").read_bytes())
    assert msk.main([str(second)]) == 0
    assert (first / "root.pem").read_bytes() == (second / "root.pem").read_bytes()
    assert (first / "cert.pem").read_bytes() != (second / "cert.pem").read_bytes()
    assert "PRIVATE" not in (first / "root.pem").read_text() + (first / "cert.pem").read_text()
    # A device with another root refuses this signing key, so the build must stop.
    msk.make(other, "development")
    (other / "root.pem").write_bytes((first / "root.pem").read_bytes())
    with pytest.raises(bai.BuildError, match="openssl verify"):
        bai.Builder(tmp_path, other, "x", "20261231T000000Z").make_keys()


def test_the_tool_keeps_the_keys_that_are_there(tmp_path: Path) -> None:
    msk.make(tmp_path, "development")
    before = {p.name: p.read_bytes() for p in tmp_path.iterdir()}
    assert set(before) == {"root-private.pem", "root.pem", "key.pem", "cert.pem"}
    assert msk.main([str(tmp_path)]) == 1
    assert {p.name: p.read_bytes() for p in tmp_path.iterdir()} == before
    assert msk.main([str(ROOT / "target" / "keys")]) == 1


def test_github_does_not_get_the_private_key_of_the_root(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    msk.make(tmp_path, "development")
    sent, run = {}, subprocess.run

    def fake(command: list[str], **options: object) -> object:
        if command[0] != "gh":
            return run(command, **options)
        sent[command[3]] = options["input"]
        return None

    monkeypatch.setattr(subprocess, "run", fake)
    assert msk.main([str(tmp_path), "--github"]) == 0
    assert sent == {secret: (tmp_path / name).read_text() for secret, name in msk.SECRETS.items()}
    assert sum("PRIVATE" in text for text in sent.values()) == 1
    workflow = (ROOT / ".github/workflows/binaries.yml").read_text()
    assert all(f"secrets.{secret} }}}}" in workflow for secret in msk.SECRETS)


def test_the_build_makes_two_levels_and_takes_an_older_key_folder(tmp_path: Path) -> None:
    builder = bai.Builder(tmp_path, tmp_path / "keys", "x", "20261231T000000Z")
    builder.make_keys()
    assert builder.root == "root.pem"
    old = tmp_path / "old"
    old.mkdir()
    for name in ("key.pem", "cert.pem"):
        (old / name).write_text("x")
    builder = bai.Builder(tmp_path, old, "x", "20261231T000000Z")
    builder.make_keys()
    assert builder.root == "cert.pem"
