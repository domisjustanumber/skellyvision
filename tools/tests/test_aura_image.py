"""The LuckFox Aura image: the SDK preparation tool and the RAUC backend for U-Boot A/B."""

from __future__ import annotations

import configparser
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import time
import tomllib
import zlib
from collections.abc import Callable, Iterator
from pathlib import Path

import aura_image as ai
import pytest

REPO_ROOT = Path(ai.__file__).resolve().parents[1]
IMAGE_DIR = REPO_ROOT / "images" / "luckfox-aura"
KERNEL_PARTS = REPO_ROOT / "kernel"
BACKEND = IMAGE_DIR / "overlay" / "usr" / "lib" / "rauc" / "rockchip-ab"

LUCKFOX_TABLE = "32K(env),512K@32K(idblock),256K(uboot),32K(meta),32M(boot),512M(oem),256M(userdata),6G(rootfs)"
BASE_NAME = "BoardConfig-EMMC-Buildroot-RV1126B-IPC.mk"
BASE_CONFIG = f"""#!/bin/bash
export RK_BOOT_MEDIUM=emmc
export LF_TARGET_ROOTFS=buildroot
export RK_UBOOT_DEFCONFIG=rv1126b_defconfig
export RK_KERNEL_DTS=rv1126b-luckfox-aura.dts
export RK_UBOOT_DEFCONFIG_FRAGMENT=rv1126b-ipc.config
export RK_BUILDROOT_DEFCONFIG=luckfox_64bit_defconfig
export RK_PARTITION_CMD_IN_ENV="{LUCKFOX_TABLE}"
export RK_PARTITION_FS_TYPE_CFG=rootfs@IGNORE@ext4,userdata@/userdata@ext4,oem@/oem@ext4
export RK_POST_OVERLAY="overlay-luckfox-buildroot-64bit"
"""


def test_parse_exports_strips_quotes_and_later_line_wins() -> None:
    text = "export A=\"1\"\nexport B=two\n# export C=3\nexport A='4'\nB=5\n"
    assert ai.parse_exports(text) == {"A": "4", "B": "two"}


def test_ab_table_keeps_the_loader_partitions_and_adds_the_slots() -> None:
    table = ai.ab_partition_table(LUCKFOX_TABLE)
    assert table == (
        "32K(env),512K@32K(idblock),256K(uboot),32K(meta),"
        "1M(misc),64M(boot_a),64M(boot_b),1536M(system_a),1536M(system_b),-(userdata)"
    )


def test_ab_table_keeps_a_device_prefix() -> None:
    table = ai.ab_partition_table(
        "blkdevparts=mmcblk0:32K(env),512K@32K(idblock),4M(uboot),-(rootfs)"
    )
    assert table.startswith(
        "blkdevparts=mmcblk0:32K(env),512K@32K(idblock),4M(uboot),1M(misc),"
    )


@pytest.mark.parametrize(
    "table",
    [
        "512K@32K(idblock),4M(uboot),-(rootfs)",  # no env
        "32K(env),512K@32K(idblock),32M(boot),4M(uboot),-(rootfs)",  # unknown order
        "32K(env),512K@32K(idblock),4M(uboot),32M(boot),8M(extra),-(rootfs)",  # unknown partition
    ],
)
def test_ab_table_stops_on_a_table_it_does_not_know(table: str) -> None:
    with pytest.raises(ai.PrepareError):
        ai.ab_partition_table(table)


def test_board_config_adds_fragments_and_board_lines_after_the_base() -> None:
    text = ai.render_board_config(BASE_CONFIG, (IMAGE_DIR / "board.mk").read_text())
    values = ai.parse_exports(text)
    assert values["RK_PARTITION_CMD_IN_ENV"] == ai.ab_partition_table(LUCKFOX_TABLE)
    assert (
        values["RK_PARTITION_FS_TYPE_CFG"]
        == "system_a@IGNORE@squashfs,userdata@/userdata@ext4"
    )
    assert (
        values["RK_UBOOT_DEFCONFIG_FRAGMENT"]
        == "rv1126b-ipc.config skellyvision-ab.config"
    )
    assert values["RK_KERNEL_DEFCONFIG_FRAGMENT"] == "skellyvision.config"
    assert values["RK_BUILD_APP_TO_OEM_PARTITION"] == "n"
    # The SDK skips the overlay when this value has more than one name.
    assert values["RK_POST_OVERLAY"] == "overlay-skellyvision"
    assert text.startswith(BASE_CONFIG)


def test_board_config_fs_types_name_only_partitions_of_the_table() -> None:
    values = ai.parse_exports(
        ai.render_board_config(BASE_CONFIG, (IMAGE_DIR / "board.mk").read_text())
    )
    names = {
        ai._partition_name(item)
        for item in values["RK_PARTITION_CMD_IN_ENV"].split(",")
    }
    for entry in values["RK_PARTITION_FS_TYPE_CFG"].split(","):
        assert entry.split("@")[0] in names


def test_append_block_replaces_an_earlier_block() -> None:
    once = ai.append_block("BR2_aarch64=y\n", "BR2_PACKAGE_RAUC=y\n")
    twice = ai.append_block(once, "BR2_PACKAGE_RAUC=y\nBR2_CCACHE=y\n")
    assert twice.count(ai.BEGIN_MARK) == 1
    assert twice.startswith("BR2_aarch64=y\n")
    assert twice.endswith("BR2_PACKAGE_RAUC=y\nBR2_CCACHE=y\n" + ai.END_MARK + "\n")


def _fake_sdk(root: Path) -> Path:
    sdk = root / "Luckfox_Aura_SDK"
    cfg = sdk / "project" / "cfg" / "BoardConfig_IPC"
    cfg.mkdir(parents=True)
    (sdk / "project" / "build.sh").write_text("#!/bin/bash\n")
    (cfg / BASE_NAME).write_text(BASE_CONFIG)
    (cfg / "BoardConfig-SD_CARD-Buildroot-RV1126B-IPC.mk").write_text(
        BASE_CONFIG.replace("RK_BOOT_MEDIUM=emmc", "RK_BOOT_MEDIUM=sd_card")
    )
    (cfg / "BoardConfig-EMMC-Debian-RV1126B-IPC.mk").write_text(
        BASE_CONFIG.replace("LF_TARGET_ROOTFS=buildroot", "LF_TARGET_ROOTFS=debian")
    )
    uboot = sdk / "sysdrv" / "source" / "uboot" / "u-boot"
    (uboot / "configs").mkdir(parents=True)
    (uboot / "configs" / "rv1126b_defconfig").write_text("")
    kernel = sdk / "sysdrv" / "source" / "kernel"
    (kernel / "arch" / "arm64" / "configs").mkdir(parents=True)
    (kernel / "arch" / "arm64" / "Kconfig").write_text("")
    (kernel / "drivers" / "media" / "i2c").mkdir(parents=True)
    for name in ai.KERNEL_DRIVERS:
        (kernel / name).write_text("/* the driver of the SDK */\n")
    (kernel / ai.KERNEL_DTS_DIR).mkdir(parents=True)
    (kernel / ai.KERNEL_DTS_DIR / "rv1126b-luckfox-aura.dts").write_text("/dts-v1/;\n")
    luckfox = cfg / "overlay" / "overlay-luckfox-buildroot-64bit" / "etc"
    (luckfox / "init.d").mkdir(parents=True)
    (luckfox / "shadow").write_text("the file of LuckFox\n")
    (luckfox / "init.d" / "S21appinit").write_text("the script of LuckFox\n")
    for name in ai.LUCKFOX_LEFT_OUT:
        (luckfox.parent / name).parent.mkdir(parents=True)
        (luckfox.parent / name).write_text("an old file of LuckFox\n")
    squashfs = sdk / ai.SQUASHFS_SCRIPT
    squashfs.parent.mkdir(parents=True)
    squashfs.write_text("mksquashfs $src $dst -noappend -comp xz\n")
    br = sdk / "sysdrv" / "tools" / "board" / "buildroot"
    br.mkdir(parents=True)
    (br / "luckfox_64bit_defconfig").write_text("BR2_aarch64=y\n")
    return sdk


def _prepare(tmp_path: Path, certificate: str, label: str) -> Path:
    bridge, keyring = tmp_path / "gige-bridge", tmp_path / "cert.pem"
    bridge.write_bytes(b"\x7fELF")
    keyring.write_text(certificate)
    return ai.prepare(
        tmp_path / "sdk", IMAGE_DIR, bridge, keyring, label, "20261229T201500Z", BASE_NAME, KERNEL_PARTS
    )


def test_prepare_changes_the_sdk(tmp_path: Path) -> None:
    sdk = _fake_sdk(tmp_path / "sdk")
    board = _prepare(tmp_path, "certificate", "0.1.0+gabc1234")

    assert board == sdk / "project" / "cfg" / "BoardConfig_IPC" / ai.BOARD_CONFIG_NAME
    assert "system_a" in ai.parse_exports(board.read_text())["RK_PARTITION_CMD_IN_ENV"]
    assert (sdk / "sysdrv/source/uboot/u-boot/configs" / ai.UBOOT_FRAGMENT).is_file()
    kernel = sdk / "sysdrv" / "source" / "kernel"
    fragment = (kernel / "arch/arm64/configs" / ai.KERNEL_FRAGMENT).read_text()
    assert "CONFIG_NET_SCH_FQ=y\n" in fragment
    assert "CONFIG_VIDEO_OV9282=y\n" in fragment
    assert "CONFIG_VIDEO_IMX219=y\n" in fragment
    for name in ai.KERNEL_DRIVERS:
        assert (kernel / name).read_bytes() == (KERNEL_PARTS / name).read_bytes()
    dts = kernel / ai.KERNEL_DTS_DIR / "rv1126b-luckfox-aura.dts"
    wanted = [f'#include "{name}"' for name in ai.BOARD_DTSI]
    assert [x for x in dts.read_text().splitlines() if "#include" in x] == wanted
    for name in ai.BOARD_DTSI:
        assert (dts.parent / name).is_file()
    defconfig = (
        sdk / "sysdrv/tools/board/buildroot/luckfox_64bit_defconfig"
    ).read_text()
    assert "BR2_PACKAGE_RAUC=y" in defconfig
    for name in ai.BOARD_FILES:
        copy = board.parent / f"{ai.BOARD_FILE_PREFIX}{name}"
        assert copy.read_bytes() == (IMAGE_DIR / name).read_bytes()
    # A second run gives the same result, and the defconfig keeps one block.
    _prepare(tmp_path, "certificate", "0.1.0+gabc1234")
    defconfig = (
        sdk / "sysdrv/tools/board/buildroot/luckfox_64bit_defconfig"
    ).read_text()
    assert defconfig.count(ai.BEGIN_MARK) == 1
    assert [x for x in dts.read_text().splitlines() if "#include" in x] == wanted


def test_the_last_overlay_has_the_files_of_this_build(tmp_path: Path) -> None:
    """A later build can have another certificate, and Buildroot does not run in each build."""
    sdk = _fake_sdk(tmp_path / "sdk")
    for build in ("first", "second"):
        board = _prepare(tmp_path, f"certificate of the {build} build", build)
        overlay = board.parent / "overlay" / ai.POST_OVERLAY
        ring = overlay / "etc" / "rauc" / "keyring.pem"
        assert ring.read_text() == f"certificate of the {build} build"
        assert (overlay / "etc" / "skellyvision-release").read_text() == f"{build}\n20261229T201500Z\n"
        assert (overlay / "usr" / "bin" / "gige-bridge").read_bytes() == b"\x7fELF"
        assert os.access(overlay / "usr" / "bin" / "gige-bridge", os.X_OK)
        script = "etc/init.d/S21appinit"
        last = overlay / script
        assert last.read_text() == (IMAGE_DIR / "overlay" / script).read_text()
        assert os.access(last, os.X_OK)
        shadow = overlay / "etc" / "shadow"
        assert shadow.read_text() == "the file of LuckFox\n"
        assert not [n for n in ai.LUCKFOX_LEFT_OUT if (overlay / n).exists()]
        assert (sdk / ai.SQUASHFS_SCRIPT).read_text() == (
            "mksquashfs $src $dst -noappend -all-root -comp xz\n"
        )


def test_a_missing_luckfox_overlay_stops_the_tool(tmp_path: Path) -> None:
    with pytest.raises(ai.PrepareError, match="overlay-gone"):
        ai.stage_overlay(
            tmp_path, "overlay-gone", IMAGE_DIR / "overlay", tmp_path, tmp_path, "x", "y"
        )


def test_an_unknown_squashfs_script_stops_the_tool(tmp_path: Path) -> None:
    script = tmp_path / "mkfs_squashfs.sh"
    with pytest.raises(ai.PrepareError):
        ai.make_root_the_owner(script)
    script.write_text("mksquashfs $src $dst\n")
    with pytest.raises(ai.PrepareError):
        ai.make_root_the_owner(script)


def test_camera_parts_stop_without_the_board_dts(tmp_path: Path) -> None:
    kernel = _fake_sdk(tmp_path) / "sysdrv" / "source" / "kernel"
    for name in ("", "other-board.dts"):
        with pytest.raises(ai.PrepareError, match="board DTS"):
            ai.add_camera_parts(kernel, KERNEL_PARTS, name)


def test_an_unknown_base_config_stops_the_tool(tmp_path: Path) -> None:
    sdk = _fake_sdk(tmp_path / "sdk")
    with pytest.raises(ai.PrepareError, match="BoardConfig-gone.mk not found"):
        ai.find_base_config(sdk, "BoardConfig-gone.mk")


# The RAUC backend. The test writes an AvbABData block into a file that stands in for the misc
# partition, as U-Boot (common/android_ab.c, lib/avb) writes it.

SHELLS = [s for s in (["sh"], ["bash"], ["busybox", "sh"]) if shutil.which(s[0])]


def _block(
    a: tuple[int, int, int], b: tuple[int, int, int], magic: bytes = b"\0AB0"
) -> bytes:
    head = magic + bytes([1, 0, 0, 0]) + bytes(a) + b"\0" + bytes(b) + b"\0" + bytes(12)
    return head + struct.pack(">I", zlib.crc32(head))


class Misc:
    def __init__(self, path: Path, shell: list[str]) -> None:
        self.path = path
        self.shell = shell

    def write(self, block: bytes) -> None:
        self.path.write_bytes(bytes(2048) + block + bytes(4096))

    def slots(self) -> tuple[list[int], list[int]]:
        data = self.path.read_bytes()
        assert len(data) == 2048 + 32 + 4096
        block = data[2048:2080]
        assert block[:4] == b"\0AB0"
        assert struct.unpack(">I", block[28:32])[0] == zlib.crc32(block[:28])
        return list(block[8:11]), list(block[12:15])

    def run(self, *args: str) -> subprocess.CompletedProcess[str]:
        env = {**os.environ, "RAUC_AB_MISC": str(self.path)}
        return subprocess.run(
            [*self.shell, str(BACKEND), *args],
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )


@pytest.fixture(params=SHELLS, ids=[" ".join(s) for s in SHELLS])
def misc(request: pytest.FixtureRequest, tmp_path: Path) -> Misc:
    return Misc(tmp_path / "misc", request.param)


def test_backend_empty_misc_reads_as_the_uboot_default(misc: Misc) -> None:
    misc.write(bytes(32))
    result = misc.run("get-primary")
    assert result.returncode == 0
    assert result.stdout.strip() == "A"


@pytest.mark.parametrize(
    ("option", "slot"),
    [("android_slotsufix=_a", "A"), ("android_slotsufix=_b", "B"), ("quiet", "")],
)
def test_backend_names_the_booted_slot(
    misc: Misc, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, option: str, slot: str
) -> None:
    command_line = tmp_path / "cmdline"
    command_line.write_text(f"mode=normal  {option} rw root=/dev/mmcblk0p7\n")
    monkeypatch.setenv("RAUC_AB_CMDLINE", str(command_line))
    result = misc.run("get-current")
    assert result.stdout.strip() == slot
    assert (result.returncode == 0) == bool(slot)


def test_backend_install_then_good_boot(misc: Misc) -> None:
    misc.write(_block((15, 0, 1), (14, 0, 1)))
    assert misc.run("set-primary", "B").returncode == 0
    assert misc.slots() == ([14, 0, 1], [15, 7, 0])
    assert misc.run("get-primary").stdout.strip() == "B"
    assert misc.run("get-state", "B").stdout.strip() == "bad"
    # U-Boot boots B and counts down. Then the start-up marks B good.
    assert misc.run("set-state", "B", "good").returncode == 0
    assert misc.slots() == ([14, 0, 1], [15, 0, 1])
    assert misc.run("get-state", "B").stdout.strip() == "good"


def test_backend_falls_back_when_the_new_slot_has_no_tries(misc: Misc) -> None:
    # U-Boot used all tries of B with no good boot. B is not bootable, so A is primary.
    misc.write(_block((14, 0, 1), (15, 0, 0)))
    assert misc.run("get-primary").stdout.strip() == "A"


def test_backend_bad_slot(misc: Misc) -> None:
    misc.write(_block((15, 0, 1), (14, 0, 1)))
    assert misc.run("set-state", "A", "bad").returncode == 0
    assert misc.slots() == ([0, 0, 0], [14, 0, 1])
    assert misc.run("get-primary").stdout.strip() == "B"
    assert misc.run("set-state", "A", "good").returncode != 0


def test_backend_refuses_unknown_arguments(misc: Misc) -> None:
    misc.write(_block((15, 0, 1), (14, 0, 1)))
    assert misc.run("set-primary", "C").returncode != 0
    assert misc.run("set-state", "A", "maybe").returncode != 0
    assert misc.run("frobnicate").returncode != 0
    assert misc.slots() == ([15, 0, 1], [14, 0, 1])


# The start-up script that sets the fq qdisc. A fake tc stands in for the program, and a folder
# for /sys/class/net.

INIT_DIR = IMAGE_DIR / "overlay" / "etc" / "init.d"
FQ_SCRIPT = INIT_DIR / "S45fq-pacing"


def _run_fq(
    shell: list[str], tmp_path: Path, tc: str | None, interfaces: list[str]
) -> tuple[subprocess.CompletedProcess[str], list[str]]:
    net = tmp_path / "net"
    net.mkdir()
    for name in interfaces:
        (net / name).mkdir()
    tools = tmp_path / "bin"
    tools.mkdir()
    calls = tmp_path / "calls"
    calls.touch()
    if tc is not None:
        (tools / "tc").write_text(f'#!/bin/sh\necho "$*" >>"{calls}"\n{tc}\n')
        (tools / "tc").chmod(0o755)
    result = subprocess.run(
        [*shell, str(FQ_SCRIPT), "start"],
        capture_output=True,
        text=True,
        env={**os.environ, "FQ_TC": str(tools / "tc"), "FQ_SYS_NET": str(net)},
        check=False,
    )
    return result, calls.read_text().splitlines()


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_fq_is_set_on_the_ethernet_interfaces_only(
    shell: list[str], tmp_path: Path
) -> None:
    result, calls = _run_fq(
        shell, tmp_path, "exit 0", ["lo", "eth0", "end1", "wlan0", "usb0"]
    )
    assert result.returncode == 0
    assert calls == [
        "qdisc replace dev eth0 root fq flow_limit 10000",
        "qdisc replace dev end1 root fq flow_limit 10000",
    ]


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
@pytest.mark.parametrize(
    ("tc", "interfaces"),
    [("exit 2", ["eth0"]), (None, ["eth0"]), ("exit 0", ["lo"])],
    ids=["no fq in the kernel", "no tc", "no interface"],
)
def test_fq_failure_does_not_stop_the_start_up(
    shell: list[str], tmp_path: Path, tc: str | None, interfaces: list[str]
) -> None:
    result, _ = _run_fq(shell, tmp_path, tc, interfaces)
    assert result.returncode == 0
    assert result.stderr


def test_start_up_scripts_run_in_a_safe_sequence() -> None:
    # rcS runs the scripts in the sequence of their names, one after the other.
    assert FQ_SCRIPT.name < BRIDGE_SCRIPT.name < "S98rauc-mark-good"
    for script in INIT_DIR.iterdir():
        assert os.access(script, os.X_OK), script.name


# The start-up script of the bridge. A shell script stands in for the program.

BRIDGE_SCRIPT = INIT_DIR / "S60gige-bridge"


def _bridge_env(tmp_path: Path, program: str) -> dict[str, str]:
    fake = tmp_path / "gige-bridge"
    fake.write_text(f'#!/bin/sh\necho "$*" >>"{tmp_path}/calls"\n{program}\n')
    fake.chmod(0o755)
    return {
        **os.environ,
        "BRIDGE_CONFIG": str(tmp_path / "bridge.toml"),
        "BRIDGE_DEFAULT": str(tmp_path / "default.toml"),
        "BRIDGE_PROGRAM": str(fake),
        "BRIDGE_PIDFILE": str(tmp_path / "pid"),
        "BRIDGE_LOG": str(tmp_path / "log"),
        "BRIDGE_WAIT": "0.1",
        "BRIDGE_STATE": str(tmp_path / "state"),
        "BRIDGE_USER": "",
    }


def _bridge(shell: list[str], action: str, env: dict[str, str]) -> str:
    result = subprocess.run(
        [*shell, str(BRIDGE_SCRIPT), action],
        capture_output=True,
        text=True,
        env=env,
        check=False,
        timeout=15,
    )
    assert result.returncode == 0
    return result.stdout


def _wait_for(done: Callable[[], bool]) -> None:
    end = time.monotonic() + 10
    while not done():
        assert time.monotonic() < end
        time.sleep(0.02)


def _kill(shell: list[str], signal: str, pid: str) -> bool:
    """Send a signal from the shell. In Git Bash, the PID of a script is not a Windows PID."""
    command = [*shell, "-c", "kill -$0 $1", signal, pid]
    return subprocess.run(command, capture_output=True, check=False).returncode == 0


@pytest.fixture
def ends_loop(shell: list[str], tmp_path: Path) -> Iterator[None]:
    """End the loop that a start-up script left in the background, also when the test fails."""
    yield
    if not (tmp_path / "pid").exists():
        return
    pid = (tmp_path / "pid").read_text().strip()
    # TERM lets the script end its own child. After its limit, the watchdog script ignores TERM.
    _kill(shell, "TERM", pid)
    end = time.monotonic() + 2
    while _kill(shell, "0", pid):
        if time.monotonic() > end:
            _kill(shell, "KILL", pid)
            break
        time.sleep(0.05)


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_bridge_does_not_start_without_a_config(
    shell: list[str], tmp_path: Path
) -> None:
    out = _bridge(shell, "start", _bridge_env(tmp_path, "exit 0"))
    assert "not started" in out
    assert not (tmp_path / "pid").exists()
    assert not (tmp_path / "calls").exists()


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_bridge_uses_the_default_config_only_without_a_config_of_the_user(
    shell: list[str], tmp_path: Path
) -> None:
    env = _bridge_env(tmp_path, "sleep 5")
    calls = tmp_path / "calls"
    for name in ("default.toml", "bridge.toml"):
        (tmp_path / name).touch()
        _bridge(shell, "start", env)
        _wait_for(calls.exists)
        _bridge(shell, "stop", env)
        assert calls.read_text() == f"run -c {tmp_path / name}\n"
        calls.unlink()


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_bridge_runs_as_its_own_user(shell: list[str], tmp_path: Path) -> None:
    if shell[0] == "busybox":
        pytest.skip("the busybox of a computer can run its own setpriv, not the fake one")
    env = _bridge_env(tmp_path, "sleep 5") | {"BRIDGE_USER": "gige-bridge"}
    tools = tmp_path / "tools"
    tools.mkdir()
    for name, end in {"setpriv": 'exec "$BRIDGE_PROGRAM" done', "chown": "", "chgrp": ""}.items():
        (tools / name).write_text(f'#!/bin/sh\necho "{name} $*" >>"{tmp_path}/rights"\n{end}\n')
        (tools / name).chmod(0o755)
    env["PATH"] = f"{tools}{os.pathsep}{env['PATH']}"
    config = tmp_path / "bridge.toml"
    config.touch()
    _bridge(shell, "start", env)
    _wait_for((tmp_path / "calls").exists)
    _bridge(shell, "stop", env)
    state = tmp_path / "state"
    assert state.is_dir()
    owner, group, start = (tmp_path / "rights").read_text().splitlines()
    assert owner == f"chown gige-bridge:gige-bridge {state}"
    assert group == f"chgrp gige-bridge {config}"
    assert start.startswith("setpriv --reuid gige-bridge --regid gige-bridge --init-groups")
    assert start.endswith(f"--no-new-privs {env['BRIDGE_PROGRAM']} run -c {config}")


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_bridge_starts_again_after_an_error_and_stops(
    shell: list[str], tmp_path: Path
) -> None:
    env = _bridge_env(tmp_path, "exit 3")
    (tmp_path / "bridge.toml").touch()
    calls = tmp_path / "calls"
    _bridge(shell, "start", env)
    _wait_for(lambda: calls.exists() and len(calls.read_text().splitlines()) >= 3)
    assert calls.read_text().splitlines()[0] == f"run -c {tmp_path / 'bridge.toml'}"
    assert "already started" in _bridge(shell, "start", env)
    pid = (tmp_path / "pid").read_text().strip()
    _bridge(shell, "stop", env)
    assert not (tmp_path / "pid").exists()
    assert not _kill(shell, "0", pid)


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_bridge_stop_ends_the_program_with_sigterm(
    shell: list[str], tmp_path: Path
) -> None:
    env = _bridge_env(
        tmp_path,
        f"""trap 'echo done >>"{tmp_path}/end"; exit 0' TERM
while :; do sleep 0.05; done""",
    )
    (tmp_path / "bridge.toml").touch()
    _bridge(shell, "start", env)
    _wait_for((tmp_path / "calls").exists)
    time.sleep(0.2)
    _bridge(shell, "stop", env)
    assert (tmp_path / "end").read_text() == "done\n"
    assert len((tmp_path / "calls").read_text().splitlines()) == 1


WIFI_FILES = [
    f"SWT6621S_{name}.bin" for name in ("DRAM_SDIO", "IRAM_SDIO", "NV_SDIO_ALONE", "SEEKWAVE_R00000")
]


# Functions, not files in PATH: the busybox shell of Ubuntu runs its own insmod and logger before PATH.
FAKE_PROGRAMS = """
insmod() { echo "${1##*/}" >>"$LOG"; }
wpa_supplicant() { echo wpa >>"$LOG"; }
logger() { cat >"$SAID"; echo end >>"$LOG"; }
. "$0"
"""


def _start_modules(shell: list[str], tmp_path: Path) -> list[str]:
    """Run S21appinit with programs that only write their names. Return the modules it loaded."""
    log = tmp_path / "log"
    log.write_text("")
    uevent = tmp_path / "sys" / "bus" / "sdio" / "devices" / "mmc1" / "uevent"
    uevent.parent.mkdir(parents=True, exist_ok=True)
    uevent.write_text("DRIVER=x\nSDIO_ID=1FFE:6621\n")
    env = {
        **os.environ,
        "LOG": str(log),
        "SAID": str(tmp_path / "said"),
        "KO_DIR": str(tmp_path / "ko"),
        "WIFI_FIRMWARE": str(tmp_path / "firmware"),
        "FIRMWARE_DIR": str(tmp_path / "run"),
        "WPA_CONFIG": str(tmp_path / "wpa.conf"),
        "SYS": str(tmp_path / "sys"),
        "WIFI_WAIT": "0",
    }
    script = INIT_DIR / "S21appinit"
    subprocess.run([*shell, "-c", FAKE_PROGRAMS, str(script), "start"], env=env, check=True, timeout=10)
    _wait_for(lambda: "end" in log.read_text())
    return log.read_text().split()[:-1]


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_wifi_starts_only_with_each_firmware_file(shell: list[str], tmp_path: Path) -> None:
    """With no firmware, the driver stops the kernel."""
    firmware = tmp_path / "firmware"
    firmware.mkdir()
    (tmp_path / "wpa.conf").touch()
    for name in WIFI_FILES:
        assert _start_modules(shell, tmp_path) == ["kmpp.ko"]
        assert name in (tmp_path / "said").read_text()
        (firmware / name).write_text("firmware")
    loaded = _start_modules(shell, tmp_path)
    assert loaded[0] == "kmpp.ko" and loaded[-2:] == ["swt6621s_wifi.ko", "wpa"]
    kept = (IMAGE_DIR / "oem-files.txt").read_text().split()
    assert {f"usr/ko/{m}" for m in loaded[:-1]} == {f for f in kept if f.endswith(".ko")}
    assert (tmp_path / "run" / "SWT6621S_NV_SDIO.bin").read_text() == "firmware"
    assert not (firmware / ".loading").exists()


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_wifi_is_off_in_one_start_after_the_driver_stopped_the_kernel(
    shell: list[str], tmp_path: Path
) -> None:
    firmware = tmp_path / "firmware"
    firmware.mkdir()
    for name in WIFI_FILES:
        (firmware / name).write_text("firmware")
    (firmware / ".loading").touch()
    assert _start_modules(shell, tmp_path) == ["kmpp.ko"]
    assert "last start stopped" in (tmp_path / "said").read_text()
    assert "swt6621s_wifi.ko" in _start_modules(shell, tmp_path)


@pytest.mark.skipif(sys.platform == "win32", reason="the SDK runs the script on Linux")
def test_only_the_files_of_the_list_stay(tmp_path: Path) -> None:
    board = tmp_path / "board"
    board.mkdir()
    for name in ai.BOARD_FILES:
        shutil.copyfile(IMAGE_DIR / name, board / f"{ai.BOARD_FILE_PREFIX}{name}")
    kept = (IMAGE_DIR / "oem-files.txt").read_text().split()
    dirs = {
        "RK_PROJECT_PACKAGE_OEM_DIR": tmp_path / "oem",
        "RK_PROJECT_PACKAGE_ROOTFS_DIR": tmp_path / "root",
        "RK_PROJECT_PACKAGE_USERDATA_DIR": tmp_path / "userdata",
        "RK_PROJECT_PATH_MEDIA": tmp_path / "media",
        "SDK_ROOT_DIR": tmp_path / "sdk",
    }
    version = ai.parse_exports((IMAGE_DIR / "board.mk").read_text())["BUILDROOT_VER"]
    images = tmp_path / "sdk/sysdrv/source/buildroot" / version / "output/images"
    images.mkdir(parents=True)
    (tmp_path / "libz.so.1").write_text("new")
    with tarfile.open(images / "rootfs.tar", "w") as tar:
        tar.add(tmp_path / "libz.so.1", "./usr/lib/libz.so.1")
    gone = ["oem/usr/lib/librknnrt.so", "oem/usr/share/a file.json", "root/usr/bin/rkwifi_server"]
    gone += ["root/lib/libz.so.1", "root/usr/bin/wpa_supplicant"]
    gone += ["root/oem/usr/lib/librockit.so", "userdata/test.sh", "media/install_to_userdata/test.sh"]
    from_sdk = (IMAGE_DIR / "sdk-files.txt").read_text().split()
    stay = [*(f"oem/{f}" for f in kept), *(f"root/{f}" for f in from_sdk)]
    for name in [*gone, *stay]:
        (tmp_path / name).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / name).touch()
    # The SDK has links between the names of the library.
    link = dirs["RK_PROJECT_PACKAGE_OEM_DIR"] / "usr/lib/librga.so"
    link.symlink_to("librga.so.2")
    script = board / ai.parse_exports((IMAGE_DIR / "board.mk").read_text())["RK_PRE_BUILD_OEM_SCRIPT"]
    env = {**os.environ, **{k: str(v) for k, v in dirs.items()}, "BUILDROOT_VER": version}
    subprocess.run(["bash", str(script)], env=env, check=True)
    assert (tmp_path / "root/usr/lib/libz.so.1").read_text() == "new"
    assert (tmp_path / "root/oem").is_dir() and (tmp_path / "root/userdata").is_dir()
    assert [f for f in gone if (tmp_path / f).exists()] == []
    assert [f for f in stay if not (tmp_path / f).exists()] == []
    assert not link.is_symlink()
    assert not (tmp_path / "oem/usr/share").exists()


WATCHDOG_SCRIPT = INIT_DIR / "S03watchdog"


def _watchdog(shell: list[str], action: str, tmp_path: Path, uptime: int) -> None:
    (tmp_path / "uptime").write_text(f"{uptime}.25 10.00\n")
    env = {
        **os.environ,
        "WATCHDOG_DEVICE": str(tmp_path / "device"),
        "WATCHDOG_STARTED": str(tmp_path / "started"),
        "WATCHDOG_UPTIME": str(tmp_path / "uptime"),
        "WATCHDOG_PIDFILE": str(tmp_path / "pid"),
        "WATCHDOG_INTERVAL": "0.05",
        "WATCHDOG_TRIAL": str(tmp_path / "trial"),
    }
    subprocess.run([*shell, str(WATCHDOG_SCRIPT), action], env=env, check=True, timeout=10)


def _fed(tmp_path: Path) -> bytes:
    device = tmp_path / "device"
    return device.read_bytes() if device.exists() else b""


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_watchdog_is_fed_and_a_stop_turns_it_off(shell: list[str], tmp_path: Path) -> None:
    (tmp_path / "started").touch()
    _watchdog(shell, "start", tmp_path, uptime=5000)
    _wait_for(lambda: len(_fed(tmp_path)) >= 4)
    _watchdog(shell, "stop", tmp_path, uptime=5000)
    _wait_for(lambda: _fed(tmp_path).endswith(b"V"))
    assert set(_fed(tmp_path)[:-1]) == {ord(".")}


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_watchdog_is_not_fed_after_the_limit_of_the_start_up(
    shell: list[str], tmp_path: Path
) -> None:
    _watchdog(shell, "start", tmp_path, uptime=119)
    _wait_for(lambda: len(_fed(tmp_path)) >= 4)
    # A new file in one step: the script must not read an empty file.
    (tmp_path / "new").write_text("120.00 10.00\n")
    (tmp_path / "new").replace(tmp_path / "uptime")
    time.sleep(0.3)
    fed = _fed(tmp_path)
    time.sleep(0.5)
    assert _fed(tmp_path) == fed
    # TERM must not turn the watchdog off now.
    assert _kill(shell, "TERM", (tmp_path / "pid").read_text().strip())
    time.sleep(0.2)
    assert b"V" not in _fed(tmp_path)


@pytest.mark.usefixtures("ends_loop")
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_the_limit_is_longer_while_an_update_is_on_trial(shell: list[str], tmp_path: Path) -> None:
    (tmp_path / "trial").touch()
    _watchdog(shell, "start", tmp_path, uptime=599)
    _wait_for(lambda: len(_fed(tmp_path)) >= 4)
    (tmp_path / "new").write_text("600.00 10.00\n")
    (tmp_path / "new").replace(tmp_path / "uptime")
    time.sleep(0.3)
    fed = _fed(tmp_path)
    time.sleep(0.5)
    assert _fed(tmp_path) == fed


@pytest.mark.parametrize("on_trial", [False, True])
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_an_update_on_trial_is_not_marked_good(
    shell: list[str], tmp_path: Path, on_trial: bool
) -> None:
    trial, done, calls = tmp_path / "trial", tmp_path / "done", tmp_path / "calls"
    if on_trial:
        trial.touch()
    rauc = tmp_path / "rauc"
    rauc.write_text(f'#!/bin/sh\necho "$@" >>"{calls}"\n')
    rauc.chmod(0o755)
    env = {
        **os.environ,
        "PATH": f"{tmp_path}{os.pathsep}{os.environ['PATH']}",
        "START_UP_TRIAL": str(trial),
        "START_UP_DONE": str(done),
    }
    script = INIT_DIR / "S98rauc-mark-good"
    subprocess.run([*shell, str(script), "start"], env=env, check=True, timeout=10)
    assert done.exists() == calls.exists() == (not on_trial)


def test_the_start_up_tells_the_watchdog_that_it_is_complete() -> None:
    assert ":-/run/start-up-done}" in WATCHDOG_SCRIPT.read_text()
    assert ":-/run/start-up-done}" in (INIT_DIR / "S98rauc-mark-good").read_text()
    update = (IMAGE_DIR / "overlay/usr/bin/skellyvision-update").read_text(encoding="utf-8")
    assert 'STARTED = ROOT / "run/start-up-done"' in update and 'DATA = ROOT / "userdata/update"' in update
    for name in ("S03watchdog", "S98rauc-mark-good"):
        assert ":-/userdata/update/trial}" in (INIT_DIR / name).read_text()


def test_the_network_has_no_login_with_a_password() -> None:
    """adbd has no password. sshd takes its options before the file on /userdata."""
    rules = (IMAGE_DIR / "overlay/etc/iptables.conf").read_text().splitlines()
    assert "-A INPUT ! -i lo -p tcp -m tcp --dport 5555 -j DROP" in rules and rules[-1] == "COMMIT"
    sshd = (INIT_DIR / "S50sshd").read_text()
    for option in ("PasswordAuthentication=no", "KbdInteractiveAuthentication=no"):
        assert f"-o {option}" in sshd


@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_usb_gadget_gets_its_controller_again(shell: list[str], tmp_path: Path) -> None:
    script = IMAGE_DIR / "overlay/usr/lib/skellyvision/bind-usb-gadget"
    udc = tmp_path / "UDC"

    def bind() -> None:
        env = {**os.environ, "GADGET_UDC": str(udc)}
        subprocess.run([*shell, str(script), "1000.usb"], env=env, check=True)

    bind()
    assert not udc.exists()
    udc.write_text("\n")
    bind()
    assert udc.read_text() == "1000.usb\n"
    udc.write_text("other.usb\n")
    bind()
    assert udc.read_text() == "other.usb\n"
    rule = (IMAGE_DIR / "overlay/lib/udev/rules.d/71-usb-gadget.rules").read_text()
    assert f'RUN+="/usr/lib/skellyvision/{script.name} %k"' in rule


@pytest.mark.parametrize("status", [0, 1])
@pytest.mark.parametrize("shell", SHELLS, ids=[" ".join(s) for s in SHELLS])
def test_receive_delay_is_set_on_the_ethernet_interfaces_only(
    shell: list[str], status: int, tmp_path: Path
) -> None:
    for name in ("lo", "eth0", "wlan0"):
        (tmp_path / "net" / name).mkdir(parents=True)
    calls = tmp_path / "calls"
    tool = tmp_path / "ethtool"
    tool.write_text(f'#!/bin/sh\necho "$*" >>"{calls}"\nexit {status}\n')
    tool.chmod(0o755)
    env = {
        **os.environ,
        "LATENCY_ETHTOOL": str(tool),
        "LATENCY_SYS_NET": str(tmp_path / "net"),
    }
    script = INIT_DIR / "S46ethernet-latency"
    result = subprocess.run([*shell, str(script), "start"], env=env, check=False)
    assert result.returncode == 0
    assert calls.read_text() == "-C eth0 rx-usecs 33\n"


def test_ptp_does_not_start_by_itself() -> None:
    config = (IMAGE_DIR / "buildroot.config").read_text()
    assert "BR2_PACKAGE_LINUXPTP=y" in config
    for name in ("S65ptp4l", "S66phc2sys"):
        lines = (INIT_DIR / name).read_text().splitlines()
        assert [x for x in lines if x and not x.startswith("#")] == ["exit 0"]


def test_rauc_works_with_a_read_only_root_and_no_clock() -> None:
    conf = configparser.ConfigParser()
    conf.read(IMAGE_DIR / "overlay" / "etc" / "rauc" / "system.conf")
    assert conf["system"]["mountprefix"].startswith("/run/")
    assert conf["system"]["data-directory"].startswith("/userdata/")
    assert conf["keyring"]["use-bundle-signing-time"] == "true"


def test_the_firmware_folder_is_a_link_to_the_folder_of_the_script() -> None:
    link = IMAGE_DIR / "overlay" / "lib" / "firmware"
    assert os.readlink(link) == "../run/firmware"
    assert "/run/firmware" in (INIT_DIR / "S21appinit").read_text()


def test_ci_does_not_hash_a_link_with_no_target() -> None:
    """hashFiles of GitHub Actions fails on a link whose target is not there."""
    broken = [p for p in IMAGE_DIR.rglob("*") if p.is_symlink() and not p.exists()]
    workflow = (REPO_ROOT / ".github" / "workflows" / "binaries.yml").read_text()
    calls = re.findall(r"hashFiles\(([^)]*images/luckfox-aura/\*\*[^)]*)\)", workflow)
    assert calls
    for call in calls:
        for link in broken:
            assert f"'!{link.relative_to(REPO_ROOT).as_posix()}'" in call


def test_ci_builds_only_for_main_a_tag_and_a_manual_run() -> None:
    workflow = (REPO_ROOT / ".github" / "workflows" / "binaries.yml").read_text()
    triggers = workflow.split("\non:\n")[1].split("\n\n")[0]
    assert triggers.split("\n") == [
        "  push:",
        "    branches: [main]",
        '    tags: ["v[0-9]*"]',
        "  workflow_dispatch:",
    ]


def test_default_config_uses_the_names_of_the_udev_rules() -> None:
    overlay = IMAGE_DIR / "overlay"
    rules = (overlay / "lib/udev/rules.d/70-csi-cameras.rules").read_text()
    default = overlay / "usr/share/gige-bridge/default.toml"
    cameras = tomllib.loads(default.read_text())["camera"]
    assert [c["channel"] for c in cameras] == [0, 1, 2, 3]
    for camera in cameras[:2]:
        for key in ("csi_video", "csi_subdev"):
            name = camera[key].removeprefix("/dev/")
            assert f'SYMLINK+="{name}"' in rules
