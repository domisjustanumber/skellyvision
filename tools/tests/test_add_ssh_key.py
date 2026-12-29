"""Tests of the tool that gives an Aura an SSH key. The device is a folder: a fake adb runs the
script of the tool there."""

import os
import subprocess
from pathlib import Path

import add_ssh_key
import pytest

DATA = "AAAAC3NzaC1lZDI1NTE5AAAAI" + "B" * 43
LINE = f"ssh-ed25519 {DATA}"


@pytest.fixture
def key(tmp_path: Path) -> Path:
    path = tmp_path / "id.pub"
    path.write_text(f"{LINE} it's; a $(comment)\n")
    return path


@pytest.fixture
def aura(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """The files of a device after its first start."""
    if os.name == "nt":
        pytest.skip("needs a Linux shell")
    root = tmp_path / "aura"
    (root / "userdata/etc/ssh").mkdir(parents=True)
    (root / "etc").mkdir()
    (root / "etc/skellyvision-release").touch()
    real = subprocess.run

    def adb(command: list[str], **options: object) -> subprocess.CompletedProcess:
        assert command[:3] == ["adb", "-d", "shell"]
        script = command[3].replace("/userdata", f"{root}/userdata")
        script = script.replace(" /etc/", f" {root}/etc/")
        return real(["sh", "-c", script], **options)

    monkeypatch.setattr(add_ssh_key.subprocess, "run", adb)
    return root


def test_a_key_is_added_one_time_and_the_other_keys_stay(aura: Path, key: Path) -> None:
    keys = aura / "userdata/etc/ssh/authorized_keys"
    keys.write_text("ssh-ed25519 other")  # No line end.
    for _ in range(2):
        assert add_ssh_key.main([str(key), "--adb", "adb"]) == 0
    assert keys.read_text() == f"ssh-ed25519 other\n{LINE}\n"
    assert keys.stat().st_mode & 0o777 == 0o600


def test_a_new_device_gets_its_first_key(aura: Path, key: Path) -> None:
    assert add_ssh_key.main([str(key), "--adb", "adb"]) == 0
    assert (aura / "userdata/etc/ssh/authorized_keys").read_text() == f"{LINE}\n"


def test_another_device_is_not_changed(
    aura: Path, key: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    (aura / "etc/skellyvision-release").unlink()
    assert add_ssh_key.main([str(key), "--adb", "adb"]) == 1
    assert "not an Aura" in capsys.readouterr().err
    assert not (aura / "userdata/etc/ssh/authorized_keys").exists()


def test_a_private_key_is_not_opened(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(Path, "read_text", lambda *_: pytest.fail("the tool read the file"))
    assert add_ssh_key.main([str(tmp_path / "id_ed25519"), "--adb", "adb"]) == 1
    assert "ends with .pub" in capsys.readouterr().err


@pytest.mark.parametrize("text", ["", "-----BEGIN KEY-----", f"{LINE}\n{LINE}", "ssh-ed25519 a'b"])
def test_a_bad_public_key_is_refused(tmp_path: Path, text: str) -> None:
    path = tmp_path / "bad.pub"
    path.write_text(text)
    with pytest.raises(add_ssh_key.AddError):
        add_ssh_key.public_key(path)


def test_a_missing_adb_is_explained(
    key: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(add_ssh_key.shutil, "which", lambda _: None)
    assert add_ssh_key.main([str(key)]) == 1
    assert "winget install" in capsys.readouterr().err
