"""The tool that builds the LuckFox Aura image on a computer. The build itself is not in the tests."""

from __future__ import annotations

import configparser
import json
import re
from pathlib import Path

import build_aura_image as bai
import pytest

ROOT = Path(bai.__file__).resolve().parents[1]
WORKFLOW = (ROOT / ".github" / "workflows" / "binaries.yml").read_text()
OLD = {"all": "a", "sdk": "s", "kernel": "k", "media": "m", "rootfs": "r"}


@pytest.mark.parametrize(
    ("old", "change", "steps"),
    [
        (None, {}, ["all"]),
        (OLD, {}, ["firmware"]),
        (OLD, {"kernel": "x"}, ["driver", "firmware"]),
        (OLD, {"rootfs": "x"}, ["rootfs", "firmware"]),
        (OLD, {"media": "x"}, ["media", "firmware"]),
        (OLD, {"kernel": "x", "rootfs": "x"}, ["driver", "rootfs", "firmware"]),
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
    (tmp_path / "tools").mkdir()
    (tmp_path / "tools" / "aura_image.py").write_text("a")
    for name in ("board.mk", "uboot-ab.config", "kernel.config", "buildroot.config"):
        (image / name).write_text("a")
    before = bai.part_hashes(tmp_path)
    (tmp_path / "kernel" / "dts" / "new.dtsi").write_text("b")
    after = bai.part_hashes(tmp_path)
    assert [k for k in before if before[k] != after[k]] == ["kernel"]
    (tmp_path / "tools" / "aura_image.py").write_text("b")
    assert [k for k in before if after[k] != bai.part_hashes(tmp_path)[k]] == ["all"]


def test_the_label_shows_changes_that_are_not_committed() -> None:
    assert bai.release_label("0.1.0", "abc1234", False) == "0.1.0+gabc1234"
    assert bai.release_label("0.1.0", "abc1234", True) == "0.1.0+gabc1234.dirty"


def test_the_manifest_is_for_the_devices_of_the_image() -> None:
    made = configparser.ConfigParser()
    made.read_string(bai.manifest("0.1.0+gabc1234", "20261229T201500Z"))
    assert made["update"]["version"] == "0.1.0+gabc1234"
    system = configparser.ConfigParser()
    conf = ROOT / bai.IMAGE_DIR / "overlay" / "etc" / "rauc" / "system.conf"
    system.read(conf)
    assert made["update"]["compatible"] == system["system"]["compatible"]


def test_the_ci_job_runs_this_tool_with_the_same_sdk() -> None:
    for value in (bai.SDK_DRIVE_ID, bai.SDK_SHA256, f'"{bai.GLIBC}"', f"WORK: {bai.MOUNT.as_posix()}\n"):
        assert value in WORKFLOW, value
    assert "python3 tools/build_aura_image.py " in WORKFLOW


def test_a_change_of_a_tool_of_the_build_starts_the_ci_job() -> None:
    """The trigger list of the job `aura` holds each tool that the build runs."""
    paths = re.search(r"paths=\(([^)]*)\)", WORKFLOW)
    assert paths
    source = Path(bai.__file__).read_text(encoding="utf-8")
    imports = [f"{n}.py" for n in re.findall(r"^(?:from|import) (\w+)", source, re.MULTILINE)]
    names = re.findall(r"\w+\.py\b", source) + imports
    used = {n for n in names if (ROOT / "tools" / n).is_file()}
    assert {"build_aura_image.py", "aura_image.py", "check_image_rootfs.py"} <= used
    assert {f"tools/{n}" for n in used} <= set(paths[1].split())


def test_the_label_of_the_command_line_wins(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    labels = []

    def builder(_work: Path, _keys: Path, label: str, _build_time: str) -> None:
        labels.append(label)
        raise bai.BuildError("stop")

    monkeypatch.setattr(bai, "check_computer", lambda _: None)
    monkeypatch.setattr(bai, "Builder", builder)
    program = tmp_path / "gige-bridge"
    program.touch()
    command = ["--work", str(tmp_path), "--bridge", str(program)]
    assert bai.main([*command, "--label", "1.2.3"]) == 1
    assert bai.main(command) == 1
    assert labels[0] == "1.2.3" and re.fullmatch(r".+\+g[0-9a-f]{7}(\.dirty)?", labels[1])


def test_a_missing_file_in_the_image_is_found() -> None:
    oem = ["usr/ko/kmpp.ko"]
    files = [*bai.REQUIRED_FILES, "oem/usr/ko/kmpp.ko"]
    lines = [f"-rwxr-xr-x 0/0 9 2026-12-22 10:00 squashfs-root/{f}" for f in files]
    lines[0] = "lrwxrwxrwx 0/0 9 2026-12-22 10:00 squashfs-root/sbin/tc -> ../usr/sbin/tc"
    assert bai.missing_files("\n".join(lines), oem) == []
    assert bai.missing_files("\n".join(lines[1:-1]), oem) == ["sbin/tc", "oem/usr/ko/kmpp.ko"]


def test_a_part_that_must_not_be_in_the_image_is_found() -> None:
    bad = ["oem/usr/lib/librknnrt.so", "rockchip_test/cpu/x.sh", "usr/bin/rkwifi_server"]
    good = ["oem/usr/ko/kmpp.ko", "usr/bin/rkwifi_server_notes"]
    lines = [f"-rwxr-xr-x 0/0 9 2026-12-22 10:00 squashfs-root/{f}" for f in [*bad, *good]]
    lines.append("drwxr-xr-x 0/0 9 2026-12-22 10:00 squashfs-root/oem/usr/ko")
    assert bai.extra_files("\n".join(lines), ["usr/ko/kmpp.ko"]) == bad


def test_an_image_with_files_of_an_earlier_build_is_found(tmp_path: Path) -> None:
    root, keys = tmp_path / "root", tmp_path / "keys"
    for folder in (root / "etc/rauc", root / "usr/bin", keys):
        folder.mkdir(parents=True)
    (tmp_path / "gige-bridge").write_bytes(b"new")
    (keys / "cert.pem").write_bytes(b"new")
    (root / "etc/skellyvision-release").write_bytes(b"1.2.3\n20261229T201500Z\n")
    (root / "usr/bin/gige-bridge").write_bytes(b"new")
    builder = bai.Builder(tmp_path, keys, "1.2.3", "20261229T201500Z")
    assert builder.stale_files(root) == ["certificate"]
    (root / "etc/rauc/keyring.pem").write_bytes(b"old")
    assert builder.stale_files(root) == ["certificate"]
    (root / "etc/rauc/keyring.pem").write_bytes(b"new")
    assert builder.stale_files(root) == []
    (root / "usr/bin/gige-bridge").write_bytes(b"old")
    assert builder.stale_files(root) == ["program"]


def test_the_work_folder_cannot_be_in_the_repository(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(bai.BuildError, match="outside the repository"):
        bai.check_computer(ROOT / "target" / "aura")


def test_half_a_key_pair_stops_the_build(tmp_path: Path) -> None:
    (tmp_path / "cert.pem").write_text("x")
    with pytest.raises(bai.BuildError, match="or none of them"):
        bai.Builder(tmp_path, tmp_path, "x", "20261229T201500Z").make_keys()


def test_a_wrong_sdk_archive_stops_the_build(tmp_path: Path) -> None:
    (tmp_path / "dl").mkdir()
    (tmp_path / "dl" / "sdk.tar.gz").write_text("not the SDK")
    with pytest.raises(bai.BuildError, match="is not the SDK of this build"):
        bai.Builder(tmp_path, tmp_path, "x", "20261229T201500Z").get_sdk()
    assert not (tmp_path / "sdk").exists()


def test_a_wrong_buildroot_archive_stops_the_build(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    folder = tmp_path / "sysdrv/tools/board/buildroot"
    folder.mkdir(parents=True)
    source = tmp_path / "download"
    source.write_bytes(b"not Buildroot")
    monkeypatch.setattr(bai, "BUILDROOT_URL", source.as_uri())
    builder = bai.Builder(tmp_path, tmp_path, "x", "20261229T201500Z")
    with pytest.raises(bai.BuildError, match="SHA-256"):
        builder.get_buildroot(tmp_path)
    assert not (folder / f"{bai.BUILDROOT}.tar.gz").exists()
    monkeypatch.setattr(bai, "BUILDROOT_SHA256", bai.file_sha256(source))
    builder.get_buildroot(tmp_path)
    assert (folder / f"{bai.BUILDROOT}.tar.gz").read_bytes() == b"not Buildroot"


def test_a_windows_folder_is_found(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    assert not bai.ignores_case(tmp_path)
    assert list(tmp_path.iterdir()) == []
    monkeypatch.setattr(bai, "ignores_case", lambda _: True)
    with pytest.raises(bai.BuildError, match="Linux file system"):
        bai.check_computer(tmp_path)


def test_the_program_container_has_the_versions_of_the_ci_job() -> None:
    dockerfile = (ROOT / bai.IMAGE_DIR / "program-container" / "Dockerfile").read_text()
    rust = re.search(r'RUST_TOOLCHAIN: "?([\d.]+)', WORKFLOW)
    assert rust and f"FROM rust:{rust[1]}-" in dockerfile
    tools = re.findall(r"(?:cargo-zigbuild|ziglang)==[\d.]+", WORKFLOW)
    assert len(tools) == 2 and all(tool in dockerfile for tool in tools)


def test_the_folders_are_binds_or_parts_of_the_volume(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("AURA_VOLUME", raising=False)
    assert bai.mount(Path("/a/keys"), "/keys", read_only=True) == [
        "--mount",
        "type=bind,src=/a/keys,dst=/keys,readonly",
    ]
    monkeypatch.setenv("AURA_VOLUME", "v")
    assert bai.mount(bai.MOUNT, bai.MOUNT)[1] == "type=volume,src=v,dst=/mnt/aura"
    keys = bai.mount(bai.MOUNT / "keys", "/keys")
    assert keys[1] == "type=volume,src=v,dst=/keys,volume-subpath=keys"


def test_the_windows_command_uses_the_container_and_its_volume() -> None:
    command = (ROOT / "tools" / "build-aura-image.cmd").read_text()
    folder = bai.IMAGE_DIR / "windows-container"
    assert folder.as_posix() in command
    dockerfile = (ROOT / folder / "Dockerfile").read_text()
    assert f"-v aura-build:{bai.MOUNT} " in command
    assert "AURA_VOLUME=aura-build" in dockerfile


def test_a_driver_for_a_different_kernel_is_wrong(tmp_path: Path) -> None:
    folder = tmp_path / "oem" / "usr" / "ko"
    folder.mkdir(parents=True)
    (folder / "new.ko").write_bytes(b"\0vermagic=6.1.197 SMP mod_unload aarch64\0")
    (folder / "old.ko").write_bytes(b"\0vermagic=6.1.141 SMP mod_unload aarch64\0")
    assert bai.wrong_drivers(tmp_path, "6.1.197") == ["old.ko"]


@pytest.mark.parametrize(("part", "deleted"), [("rootfs", True), ("kernel", False)])
def test_a_changed_root_file_system_starts_with_no_old_files(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, part: str, deleted: bool
) -> None:
    sdk = tmp_path / "sdk"
    (sdk / "output/image").mkdir(parents=True)
    (tmp_path / "logs").mkdir()
    (tmp_path / "built.json").write_text(json.dumps(bai.part_hashes(ROOT) | {part: "old"}))
    commands = []
    builder = bai.Builder(tmp_path, tmp_path, "x", "20261229T201500Z")
    monkeypatch.setattr(builder, "container", lambda *command, **_: commands.append(command))
    builder.build(sdk, full=False)
    removed = [command[-1].name for command in commands if command[0] == "rm"]
    assert removed == (["output"] if deleted else [])
    assert "build.sh" in str(commands[1 if deleted else 0])
