"""The tool that builds the LuckFox Aura image on a computer. The build itself is not in the tests."""

from __future__ import annotations

import configparser
from pathlib import Path

import build_aura_image as bai
import pytest

ROOT = Path(bai.__file__).resolve().parents[1]
WORKFLOW = (ROOT / ".github" / "workflows" / "binaries.yml").read_text()
OLD = {"all": "a", "sdk": "s", "kernel": "k", "rootfs": "r"}


@pytest.mark.parametrize(
    ("old", "change", "steps"),
    [
        (None, {}, ["all"]),
        (OLD, {}, ["firmware"]),
        (OLD, {"kernel": "x"}, ["kernel", "firmware"]),
        (OLD, {"rootfs": "x"}, ["rootfs", "firmware"]),
        (OLD, {"kernel": "x", "rootfs": "x"}, ["kernel", "rootfs", "firmware"]),
        (OLD, {"all": "x", "kernel": "x"}, ["all"]),
        (OLD, {"sdk": "x"}, ["all"]),
        ({}, {}, ["all"]),
    ],
)
def test_a_later_build_makes_only_the_changed_parts(
    old: dict[str, str] | None, change: dict[str, str], steps: list[str]
) -> None:
    assert bai.build_steps(old, OLD | change) == steps


def test_each_input_file_is_there_and_changes_its_part(tmp_path: Path) -> None:
    for names in bai.PARTS.values():
        for name in names:
            assert (ROOT / bai.IMAGE_DIR / name).exists(), name
    image = tmp_path / bai.IMAGE_DIR
    (image / "build-container").mkdir(parents=True)
    (tmp_path / "kernel" / "dts").mkdir(parents=True)
    for name in ("board.mk", "uboot-ab.config", "kernel.config", "buildroot.config"):
        (image / name).write_text("a")
    before = bai.part_hashes(tmp_path)
    (tmp_path / "kernel" / "dts" / "new.dtsi").write_text("b")
    after = bai.part_hashes(tmp_path)
    assert [k for k in before if before[k] != after[k]] == ["kernel"]


def test_the_label_shows_changes_that_are_not_committed() -> None:
    assert bai.release_label("0.1.0", "abc1234", False) == "0.1.0+gabc1234"
    assert bai.release_label("0.1.0", "abc1234", True) == "0.1.0+gabc1234.dirty"


def test_the_manifest_is_for_the_devices_of_the_image() -> None:
    made = configparser.ConfigParser()
    made.read_string(bai.manifest("0.1.0+gabc1234"))
    assert made["update"]["version"] == "0.1.0+gabc1234"
    system = configparser.ConfigParser()
    conf = ROOT / bai.IMAGE_DIR / "overlay" / "etc" / "rauc" / "system.conf"
    system.read(conf)
    assert made["update"]["compatible"] == system["system"]["compatible"]


def test_the_ci_job_has_the_same_values() -> None:
    for value in (bai.SDK_DRIVE_ID, bai.SDK_SHA256, bai.BASE_CONFIG, f'"{bai.GLIBC}"'):
        assert value in WORKFLOW, value
    assert f"for f in {' '.join(bai.REQUIRED_FILES)}; do" in WORKFLOW
    for line in bai.manifest("$LABEL").splitlines():
        assert f"          {line}\n" in WORKFLOW or not line
    assert "images/luckfox-aura/build-container\n" in WORKFLOW


def test_a_missing_file_in_the_image_is_found() -> None:
    lines = [f"-rwxr-xr-x 0/0 9 2026-12-22 10:00 squashfs-root/{f}" for f in bai.REQUIRED_FILES]
    lines[0] = "lrwxrwxrwx 0/0 9 2026-12-22 10:00 squashfs-root/sbin/tc -> ../usr/sbin/tc"
    assert bai.missing_files("\n".join(lines)) == []
    assert bai.missing_files("\n".join(lines[1:])) == ["sbin/tc"]


def test_the_work_folder_cannot_be_in_the_repository(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(bai.BuildError, match="outside the repository"):
        bai.check_computer(ROOT / "target" / "aura")


def test_half_a_key_pair_stops_the_build(tmp_path: Path) -> None:
    (tmp_path / "cert.pem").write_text("x")
    with pytest.raises(bai.BuildError, match="or none of them"):
        bai.Builder(tmp_path, tmp_path, "x").make_keys()


def test_a_wrong_sdk_archive_stops_the_build(tmp_path: Path) -> None:
    (tmp_path / "dl").mkdir()
    (tmp_path / "dl" / "sdk.tar.gz").write_text("not the SDK")
    with pytest.raises(bai.BuildError, match="is not the SDK of this build"):
        bai.Builder(tmp_path, tmp_path, "x").get_sdk()
    assert not (tmp_path / "sdk").exists()
