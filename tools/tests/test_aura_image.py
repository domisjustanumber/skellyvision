"""The LuckFox Aura image: the SDK preparation tool and the RAUC backend for U-Boot A/B."""

from __future__ import annotations

import os
import shutil
import struct
import subprocess
import zlib
from pathlib import Path

import aura_image as ai
import pytest

REPO_ROOT = Path(ai.__file__).resolve().parents[1]
IMAGE_DIR = REPO_ROOT / "images" / "luckfox-aura"
BACKEND = IMAGE_DIR / "overlay" / "usr" / "lib" / "rauc" / "rockchip-ab"

LUCKFOX_TABLE = "32K(env),512K@32K(idblock),256K(uboot),32K(meta),32M(boot),512M(oem),256M(userdata),6G(rootfs)"
BASE_CONFIG = f"""#!/bin/bash
export RK_BOOT_MEDIUM=emmc
export LF_TARGET_ROOTFS=buildroot
export RK_UBOOT_DEFCONFIG=rv1126b_defconfig
export RK_UBOOT_DEFCONFIG_FRAGMENT=rv1126b-ipc.config
export RK_BUILDROOT_DEFCONFIG=luckfox_64bit_defconfig
export RK_PARTITION_CMD_IN_ENV="{LUCKFOX_TABLE}"
export RK_PARTITION_FS_TYPE_CFG=rootfs@IGNORE@ext4,userdata@/userdata@ext4,oem@/oem@ext4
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
    (cfg / "BoardConfig-EMMC-Buildroot-RV1126B-IPC.mk").write_text(BASE_CONFIG)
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
    br = sdk / "sysdrv" / "tools" / "board" / "buildroot"
    br.mkdir(parents=True)
    (br / "luckfox_64bit_defconfig").write_text("BR2_aarch64=y\n")
    return sdk


def test_prepare_changes_the_sdk(tmp_path: Path) -> None:
    sdk = _fake_sdk(tmp_path / "sdk")
    bridge = tmp_path / "gige-bridge"
    bridge.write_bytes(b"\x7fELF")
    keyring = tmp_path / "cert.pem"
    keyring.write_text("-----BEGIN CERTIFICATE-----\n")
    overlay = tmp_path / "overlay"

    board = ai.prepare(
        tmp_path / "sdk", IMAGE_DIR, bridge, keyring, "0.1.0+gabc1234", overlay
    )

    assert board == sdk / "project" / "cfg" / "BoardConfig_IPC" / ai.BOARD_CONFIG_NAME
    assert "system_a" in ai.parse_exports(board.read_text())["RK_PARTITION_CMD_IN_ENV"]
    assert (sdk / "sysdrv/source/uboot/u-boot/configs" / ai.UBOOT_FRAGMENT).is_file()
    assert (
        sdk / "sysdrv/source/kernel/arch/arm64/configs" / ai.KERNEL_FRAGMENT
    ).is_file()
    defconfig = (
        sdk / "sysdrv/tools/board/buildroot/luckfox_64bit_defconfig"
    ).read_text()
    assert "BR2_PACKAGE_RAUC=y" in defconfig
    assert f'BR2_ROOTFS_OVERLAY="{overlay.resolve()}"' in defconfig
    assert os.access(overlay / "usr/bin/gige-bridge", os.X_OK)
    assert (overlay / "etc/rauc/keyring.pem").read_text().startswith("-----BEGIN")
    assert (overlay / "etc/rauc/system.conf").is_file()
    assert (overlay / "etc/skellyvision-release").read_text() == "0.1.0+gabc1234\n"

    # A second run gives the same result: the new BoardConfig is not a base, and the defconfig
    # keeps one block.
    ai.prepare(tmp_path / "sdk", IMAGE_DIR, bridge, keyring, "0.1.0+gabc1234", overlay)
    defconfig = (
        sdk / "sysdrv/tools/board/buildroot/luckfox_64bit_defconfig"
    ).read_text()
    assert defconfig.count(ai.BEGIN_MARK) == 1


def test_prepare_stops_when_the_base_is_not_clear(tmp_path: Path) -> None:
    sdk = _fake_sdk(tmp_path / "sdk")
    cfg = sdk / "project" / "cfg" / "BoardConfig_IPC"
    shutil.copy(
        cfg / "BoardConfig-EMMC-Buildroot-RV1126B-IPC.mk",
        cfg / "BoardConfig-EMMC-Buildroot-Other.mk",
    )
    with pytest.raises(ai.PrepareError, match="--base-config"):
        ai.find_base_config(sdk)
    assert (
        ai.find_base_config(sdk, "BoardConfig-EMMC-Buildroot-Other.mk").name
        == "BoardConfig-EMMC-Buildroot-Other.mk"
    )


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
    assert FQ_SCRIPT.name < "S98rauc-mark-good"
    for script in INIT_DIR.iterdir():
        assert os.access(script, os.X_OK), script.name
