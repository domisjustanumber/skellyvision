"""Prepare the LuckFox Aura SDK to build the SkellyVision eMMC image with A/B slots.

The CI job `aura` of `.github/workflows/binaries.yml` and `tools/build_aura_image.py` run this tool
after they extract the SDK.
The tool starts from the LuckFox eMMC Buildroot BoardConfig and changes only what the A/B image
needs:

- a new BoardConfig next to the LuckFox one, with the A/B partition table and the lines of
  `images/luckfox-aura/board.mk`;
- the U-Boot and kernel fragments in the SDK source trees;
- the parts of `kernel/` for the CSI cameras: the sensor drivers over those of the SDK, their lines in
  the kernel fragment, and their device tree files, which the board DTS includes at its end;
- the lines of `images/luckfox-aura/buildroot.config` at the end of the LuckFox Buildroot defconfig;
- the last overlay of the SDK, with the files of the LuckFox overlays, the files of
  `images/luckfox-aura/overlay`, the `gige-bridge` program, the RAUC keyring, the release label and the build time.
  The SDK copies it in each build, after the packaging step that writes some files itself, for
  example `S21appinit`. It is one folder, because the SDK skips `RK_POST_OVERLAY` when it has more
  than one name;
- the script `images/luckfox-aura/leave-out.sh` and its list of files next to the BoardConfig. The SDK
  runs it in each build. It leaves out the parts that the bridge does not need;
- the option `-all-root` in the squashfs script of the SDK, so each file has the owner root.

The tool prints the name of the new BoardConfig. Give it to `./build.sh lunch`.
"""

from __future__ import annotations

import argparse
import re
import shutil
import sys
from pathlib import Path

BOARD_CONFIG_NAME = "BoardConfig-SkellyVision-AB.mk"
UBOOT_FRAGMENT = "skellyvision-ab.config"
KERNEL_FRAGMENT = "skellyvision.config"
KERNEL_DRIVERS = ["drivers/media/i2c/ov9282.c", "drivers/media/i2c/imx219.c"]
KERNEL_DTS_DIR = "arch/arm64/boot/dts/rockchip"
# In this sequence: the first file removes the cameras of the board DTS that the second replaces, and the
# IMX219 file adds a camera to the port that the file before it turns on.
BOARD_DTSI = [
    "rv1126b-aura-stock-cameras-off.dtsi",
    "rv1126b-aura-csi0-ov9281.dtsi",
    "rv1126b-aura-csi1-ov9281.dtsi",
    "rv1126b-aura-csi1-imx219.dtsi",
    "rv1126b-aura-watchdog.dtsi",
]
# The overlay that the SDK copies last, in the folder `overlay` next to the BoardConfig.
POST_OVERLAY = "overlay-skellyvision"
# The files of `images/luckfox-aura` that go next to the BoardConfig, with this prefix. `board.mk` has the
# name of the script, and the script has the names of the lists.
BOARD_FILES = ["leave-out.sh", "oem-files.txt", "sdk-files.txt"]
BOARD_FILE_PREFIX = "skellyvision-"
# Old files of the LuckFox overlay that would replace the ones of Buildroot.
LUCKFOX_LEFT_OUT = ["bin/busybox", "usr/lib/libc.so.6"]
SQUASHFS_SCRIPT = "sysdrv/tools/pc/mksquashfs/mkfs_squashfs.sh"
DEFAULT_BUILDROOT_DEFCONFIG = "luckfox_defconfig"
BEGIN_MARK = "# >>> skellyvision image (tools/aura_image.py)"
END_MARK = "# <<< skellyvision image"
DTS_BEGIN_MARK = "/* >>> skellyvision image (tools/aura_image.py) */"
DTS_END_MARK = "/* <<< skellyvision image */"

# The partitions of the LuckFox table that the A/B table replaces. Each other partition must come
# before them, and stays where it is.
REPLACED = {"boot", "rootfs", "oem", "userdata", "media", "misc", "system"}
# The partitions after the kept ones. U-Boot keeps its A/B state in misc. The last partition takes
# the rest of the eMMC.
AB_PARTITIONS = [
    "1M(misc)",
    "64M(boot_a)",
    "64M(boot_b)",
    "1536M(system_a)",
    "1536M(system_b)",
    "-(userdata)",
]

_EXPORT = re.compile(r"^\s*export\s+([A-Za-z_][A-Za-z0-9_]*)=(.*?)\s*$")


class PrepareError(Exception):
    """The SDK does not have the form that this tool expects."""


def parse_exports(text: str) -> dict[str, str]:
    """Return the values of the `export NAME=value` lines. A later line wins."""
    values: dict[str, str] = {}
    for line in text.splitlines():
        match = _EXPORT.match(line)
        if not match:
            continue
        name, value = match.groups()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        values[name] = value
    return values


def _shallow_dirs(path: Path, depth: int) -> list[Path]:
    """Return `path` and its sub-folders, at most `depth` levels down."""
    if not path.is_dir():
        return []
    found, level = [path], [path]
    for _ in range(depth):
        level = sorted(
            c
            for d in level
            for c in d.iterdir()
            if c.is_dir() and not c.name.startswith(".")
        )
        found += level
    return found


def find_sdk_root(path: Path) -> Path:
    """Return the SDK folder: the folder with `project/build.sh`, at most two levels down."""
    found = [
        d for d in _shallow_dirs(path, 2) if (d / "project" / "build.sh").is_file()
    ]
    if len(found) != 1:
        raise PrepareError(
            f"expected one SDK with project/build.sh under {path}, found {[str(f) for f in found]}"
        )
    return found[0]


def find_base_config(sdk: Path, name: str) -> Path:
    """Return the LuckFox BoardConfig with the file name `name`."""
    configs = sorted((sdk / "project" / "cfg").rglob("BoardConfig*.mk"))
    named = [p for p in configs if p.name == name]
    if len(named) != 1:
        raise PrepareError(
            f"BoardConfig {name} not found; there are: {[p.name for p in configs]}"
        )
    return named[0]


def _partition_name(item: str) -> str:
    match = re.search(r"\(([^)]*)\)", item)
    if not match:
        raise PrepareError(f"partition entry without a name: {item!r}")
    return match.group(1).split(":")[0]


def ab_partition_table(base: str) -> str:
    """Return the A/B partition table made from the LuckFox table `base`.

    The partitions before the first replaced partition stay, with their sizes and offsets. They
    hold the U-Boot environment, the loader and U-Boot. The A/B partitions follow them.
    """
    prefix = ""
    body = base.strip()
    head, sep, rest = body.partition(":")
    if sep and "(" not in head:
        prefix, body = head + ":", rest
    items = [item.strip() for item in body.split(",") if item.strip()]
    kept: list[str] = []
    replaced_seen: list[str] = []
    for item in items:
        name = _partition_name(item)
        if name in REPLACED:
            replaced_seen.append(name)
            continue
        if replaced_seen:
            raise PrepareError(
                f"partition {name!r} comes after {replaced_seen}; the A/B table does not know where "
                "to put it"
            )
        kept.append(item)
    names = [_partition_name(item) for item in kept]
    for needed in ("env", "idblock", "uboot"):
        if needed not in names:
            raise PrepareError(
                f"the LuckFox table has no {needed!r} partition: {base!r}"
            )
    return prefix + ",".join(kept + AB_PARTITIONS)


def _with_fragment(current: str | None, fragment: str) -> str:
    parts = (current or "").split()
    if fragment not in parts:
        parts.append(fragment)
    return " ".join(parts)


def render_board_config(base_text: str, board_mk: str) -> str:
    """Return the new BoardConfig: the LuckFox text, then board.mk, then the computed lines."""
    values = parse_exports(base_text)
    table = values.get("RK_PARTITION_CMD_IN_ENV")
    if not table:
        raise PrepareError("the LuckFox BoardConfig has no RK_PARTITION_CMD_IN_ENV")
    uboot = _with_fragment(values.get("RK_UBOOT_DEFCONFIG_FRAGMENT"), UBOOT_FRAGMENT)
    kernel = _with_fragment(values.get("RK_KERNEL_DEFCONFIG_FRAGMENT"), KERNEL_FRAGMENT)
    computed = [
        f'export RK_PARTITION_CMD_IN_ENV="{ab_partition_table(table)}"',
        f'export RK_UBOOT_DEFCONFIG_FRAGMENT="{uboot}"',
        f'export RK_KERNEL_DEFCONFIG_FRAGMENT="{kernel}"',
        f'export RK_POST_OVERLAY="{POST_OVERLAY}"',
    ]
    return "\n".join(
        [
            base_text.rstrip("\n"),
            "",
            BEGIN_MARK,
            board_mk.rstrip("\n"),
            *computed,
            END_MARK,
            "",
        ]
    )


def append_block(
    text: str, block: str, begin: str = BEGIN_MARK, end_mark: str = END_MARK
) -> str:
    """Return `text` with `block` between the marks at its end. An earlier block is replaced."""
    start = text.find(begin)
    if start != -1:
        end = text.find(end_mark, start)
        if end == -1:
            raise PrepareError("a begin mark with no end mark")
        text = text[:start] + text[end + len(end_mark) :].lstrip("\n")
    return (
        text.rstrip("\n")
        + "\n"
        + begin
        + "\n"
        + block.rstrip("\n")
        + "\n"
        + end_mark
        + "\n"
    )


def stage_overlay(
    overlays: Path, names: str, ours: Path, bridge: Path, keyring: Path, label: str, build: str
) -> None:
    """Make the one overlay that the SDK copies last: the LuckFox overlays, then `ours`, the
    program, the keyring, the release label and the build time."""
    sources = [overlays / name for name in names.split()]
    for source in sources:
        if not source.is_dir():
            raise PrepareError(f"the SDK does not have the overlay {source}")
    dest = overlays / POST_OVERLAY
    if dest.exists():
        shutil.rmtree(dest)
    for source in sources:
        shutil.copytree(source, dest, symlinks=True, dirs_exist_ok=True)
    for name in LUCKFOX_LEFT_OUT:
        (dest / name).unlink(missing_ok=True)
    shutil.copytree(ours, dest, symlinks=True, dirs_exist_ok=True)
    program = dest / "usr" / "bin" / "gige-bridge"
    program.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(bridge, program)
    program.chmod(0o755)
    shutil.copyfile(keyring, dest / "etc" / "rauc" / "keyring.pem")
    (dest / "etc" / "skellyvision-release").write_text(f"{label}\n{build}\n")


def _defconfig_paths(sdk: Path, name: str) -> list[Path]:
    paths = [sdk / "sysdrv" / "tools" / "board" / "buildroot" / name]
    # An SDK can hold an extracted Buildroot. Its make step then does not copy the defconfig again.
    paths += sorted(
        (sdk / "sysdrv" / "source" / "buildroot").glob(f"buildroot-*/configs/{name}")
    )
    return [p for p in paths if p.is_file()]


def _source_tree(sdk: Path, kind: str, marker: str) -> Path:
    """Return the source tree under sysdrv/source/<kind> that holds the file `marker`."""
    found = [
        d
        for d in _shallow_dirs(sdk / "sysdrv" / "source" / kind, 2)
        if (d / marker).is_file()
    ]
    if len(found) != 1:
        raise PrepareError(
            f"expected one {kind} source with {marker}, found {[str(f) for f in found]}"
        )
    return found[0]


def add_camera_parts(kernel: Path, parts: Path, dts_name: str) -> Path:
    """Put the drivers and the DTS files of `parts` in the kernel source. Return the board DTS."""
    for name in KERNEL_DRIVERS:
        if not (kernel / name).is_file():
            raise PrepareError(f"the SDK kernel has no {name}")
    dts_dir = kernel / KERNEL_DTS_DIR
    dts = dts_dir / f"{Path(dts_name).name.removesuffix('.dts')}.dts"
    if not dts_name or not dts.is_file():
        raise PrepareError(f"board DTS {dts_name!r} not found in {KERNEL_DTS_DIR}")
    for name in KERNEL_DRIVERS:
        shutil.copy2(parts / name, kernel / name)
    for name in BOARD_DTSI:
        shutil.copy2(parts / "dts" / name, dts_dir / name)
    includes = "\n".join(f'#include "{name}"' for name in BOARD_DTSI)
    dts.write_text(
        append_block(dts.read_text(), includes, DTS_BEGIN_MARK, DTS_END_MARK)
    )
    return dts


def make_root_the_owner(script: Path) -> None:
    """Add `-all-root` to each mksquashfs call. The build does not run as root, and the root file
    system is read-only, so a start-up script cannot correct an owner. sshd needs root as the
    owner of /var/empty."""
    if not script.is_file():
        raise PrepareError(f"the SDK has no {SQUASHFS_SCRIPT}")
    text = script.read_text()
    if "-all-root" in text:
        return
    if "-noappend" not in text:
        raise PrepareError(f"no mksquashfs call with -noappend in {SQUASHFS_SCRIPT}")
    script.write_text(text.replace("-noappend", "-noappend -all-root"))


def prepare(
    sdk: Path,
    image_dir: Path,
    bridge: Path,
    keyring: Path,
    label: str,
    build: str,
    base_name: str,
    kernel_parts: Path = Path("kernel"),
) -> Path:
    """Change the SDK as the module docstring says. Return the path of the new BoardConfig."""
    sdk = find_sdk_root(sdk)
    base = find_base_config(sdk, base_name)
    base_text = base.read_text()
    values = parse_exports(base_text)

    board = base.parent / BOARD_CONFIG_NAME
    board.write_text(
        render_board_config(base_text, (image_dir / "board.mk").read_text())
    )

    for name in BOARD_FILES:
        shutil.copyfile(image_dir / name, base.parent / f"{BOARD_FILE_PREFIX}{name}")

    stage_overlay(
        base.parent / "overlay",
        values.get("RK_POST_OVERLAY", ""),
        image_dir / "overlay",
        bridge,
        keyring,
        label,
        build,
    )
    make_root_the_owner(sdk / SQUASHFS_SCRIPT)

    uboot = _source_tree(sdk, "uboot", "configs/rv1126b_defconfig")
    shutil.copy2(image_dir / "uboot-ab.config", uboot / "configs" / UBOOT_FRAGMENT)
    kernel = _source_tree(sdk, "kernel", "arch/arm64/Kconfig")
    (kernel / "arch" / "arm64" / "configs" / KERNEL_FRAGMENT).write_text(
        (image_dir / "kernel.config").read_text()
        + "\n"
        + (kernel_parts / "config" / "csi.config").read_text()
    )
    dts = add_camera_parts(kernel, kernel_parts, values.get("RK_KERNEL_DTS", ""))

    defconfig = values.get("RK_BUILDROOT_DEFCONFIG") or DEFAULT_BUILDROOT_DEFCONFIG
    paths = _defconfig_paths(sdk, defconfig)
    if not paths:
        raise PrepareError(f"Buildroot defconfig {defconfig} not found in the SDK")
    block = (image_dir / "buildroot.config").read_text()
    for path in paths:
        path.write_text(append_block(path.read_text(), block))

    print(f"Base BoardConfig: {base.relative_to(sdk)}", file=sys.stderr)
    print(f"Board DTS: {dts.relative_to(sdk)}", file=sys.stderr)
    print(
        f"Partitions: {parse_exports(board.read_text())['RK_PARTITION_CMD_IN_ENV']}",
        file=sys.stderr,
    )
    print(
        f"Buildroot defconfig: {', '.join(str(p.relative_to(sdk)) for p in paths)}",
        file=sys.stderr,
    )
    return board


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sdk", type=Path, required=True, help="the extracted SDK")
    parser.add_argument("--image-dir", type=Path, default=Path("images/luckfox-aura"))
    parser.add_argument(
        "--kernel-parts",
        type=Path,
        default=Path("kernel"),
        help="the folder with the CSI camera parts",
    )
    parser.add_argument(
        "--bridge", type=Path, required=True, help="the aarch64 gige-bridge program"
    )
    parser.add_argument(
        "--keyring", type=Path, required=True, help="the RAUC certificate (PEM)"
    )
    parser.add_argument(
        "--label", required=True, help="the release label, for example 0.1.0+gabc1234"
    )
    parser.add_argument(
        "--build-time", required=True, help="for example 20261229T201500Z, in UTC"
    )
    parser.add_argument(
        "--base-config",
        required=True,
        help="the file name of the LuckFox BoardConfig to start from",
    )
    args = parser.parse_args(argv)
    try:
        board = prepare(
            args.sdk,
            args.image_dir,
            args.bridge,
            args.keyring,
            args.label,
            args.build_time,
            args.base_config,
            args.kernel_parts,
        )
    except PrepareError as error:
        print(f"aura_image: {error}", file=sys.stderr)
        return 1
    print(board.name)
    return 0


if __name__ == "__main__":
    sys.exit(main())
