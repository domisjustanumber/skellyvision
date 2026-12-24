"""Prepare the LuckFox Aura SDK to build the SkellyVision eMMC image with A/B slots.

The CI job `aura` of `.github/workflows/binaries.yml` and `tools/build_aura_image.py` run this tool
after they extract the SDK.
The tool starts from the LuckFox eMMC Buildroot BoardConfig and changes only what the A/B image
needs:

- a new BoardConfig next to the LuckFox one, with the A/B partition table and the lines of
  `images/luckfox-aura/board.mk`;
- the U-Boot and kernel fragments in the SDK source trees;
- the parts of `kernel/` for the CSI cameras: the sensor driver over the one of the SDK, its line in
  the kernel fragment, and its device tree files, which the board DTS includes at its end;
- the lines of `images/luckfox-aura/buildroot.config` at the end of the LuckFox Buildroot defconfig;
- a staged overlay with the files of `images/luckfox-aura/overlay`, the `gige-bridge` program,
  the RAUC keyring and the release label;
- the files of `images/luckfox-aura/overlay` a second time, in the last overlay of the SDK. The
  packaging step of the SDK writes some files after Buildroot, for example `S21appinit`. The SDK
  skips `RK_POST_OVERLAY` when it has more than one name, so one folder holds the files of the
  LuckFox overlays and then the files of this repository;
- the option `-all-root` in the squashfs script of the SDK, so each file has the owner root.

The tool prints the name of the new BoardConfig. Give it to `./build.sh lunch`.
"""

from __future__ import annotations

import argparse
import re
import shutil
import stat
import sys
from pathlib import Path

BOARD_CONFIG_NAME = "BoardConfig-SkellyVision-AB.mk"
UBOOT_FRAGMENT = "skellyvision-ab.config"
KERNEL_FRAGMENT = "skellyvision.config"
KERNEL_DRIVER = "drivers/media/i2c/ov9282.c"
KERNEL_DTS_DIR = "arch/arm64/boot/dts/rockchip"
# In this sequence: the first file removes the cameras of the board DTS that the second replaces.
BOARD_DTSI = [
    "rv1126b-aura-stock-cameras-off.dtsi",
    "rv1126b-aura-csi0-ov9281.dtsi",
    "rv1126b-aura-csi1-ov9281.dtsi",
    "rv1126b-aura-watchdog.dtsi",
]
# The overlay that the SDK copies last, in the folder `overlay` next to the BoardConfig.
POST_OVERLAY = "overlay-skellyvision"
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


def find_base_config(sdk: Path, name: str | None = None) -> Path:
    """Return the LuckFox BoardConfig for eMMC and Buildroot.

    With `name`, return the BoardConfig with that file name. Else return the one BoardConfig that
    sets RK_BOOT_MEDIUM=emmc and does not set another root file system than Buildroot.
    """
    configs = sorted(
        p
        for p in (sdk / "project" / "cfg").rglob("BoardConfig*.mk")
        if p.name != BOARD_CONFIG_NAME
    )
    if name:
        named = [p for p in configs if p.name == name]
        if len(named) != 1:
            raise PrepareError(
                f"BoardConfig {name} not found; there are: {[p.name for p in configs]}"
            )
        return named[0]
    matches = []
    for path in configs:
        values = parse_exports(path.read_text(errors="replace"))
        if values.get("RK_BOOT_MEDIUM") != "emmc":
            continue
        if values.get("LF_TARGET_ROOTFS", "buildroot") != "buildroot":
            continue
        matches.append(path)
    if len(matches) != 1:
        raise PrepareError(
            "expected one eMMC Buildroot BoardConfig, found "
            f"{[str(p.relative_to(sdk)) for p in matches] or 'none'}; "
            f"all BoardConfigs: {[str(p.relative_to(sdk)) for p in configs]}. "
            "Give one with --base-config."
        )
    return matches[0]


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


def stage_post_overlay(overlays: Path, names: str, ours: Path) -> Path:
    """Make the one overlay that the SDK copies last: the LuckFox overlays, then `ours`."""
    sources = [overlays / name for name in names.split()]
    for source in sources:
        if not source.is_dir():
            raise PrepareError(f"the SDK does not have the overlay {source}")
    dest = overlays / POST_OVERLAY
    if dest.exists():
        shutil.rmtree(dest)
    for source in [*sources, ours]:
        shutil.copytree(source, dest, symlinks=True, dirs_exist_ok=True)
    return dest


def stage_overlay(
    source: Path, dest: Path, bridge: Path, keyring: Path, label: str
) -> None:
    """Copy the overlay to `dest` and add the program, the keyring and the release label."""
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(source, dest, symlinks=True)
    program = dest / "usr" / "bin" / "gige-bridge"
    program.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(bridge, program)
    program.chmod(program.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    ring = dest / "etc" / "rauc" / "keyring.pem"
    ring.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(keyring, ring)
    (dest / "etc" / "skellyvision-release").write_text(label + "\n")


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
    """Put the driver and the DTS files of `parts` in the kernel source. Return the board DTS."""
    driver = kernel / KERNEL_DRIVER
    if not driver.is_file():
        raise PrepareError(f"the SDK kernel has no {KERNEL_DRIVER}")
    dts_dir = kernel / KERNEL_DTS_DIR
    dts = dts_dir / f"{Path(dts_name).name.removesuffix('.dts')}.dts"
    if not dts_name or not dts.is_file():
        raise PrepareError(f"board DTS {dts_name!r} not found in {KERNEL_DTS_DIR}")
    shutil.copy2(parts / KERNEL_DRIVER, driver)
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
    overlay_dest: Path,
    base_name: str | None = None,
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

    stage_post_overlay(
        base.parent / "overlay", values.get("RK_POST_OVERLAY", ""), image_dir / "overlay"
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

    stage_overlay(image_dir / "overlay", overlay_dest, bridge, keyring, label)
    defconfig = values.get("RK_BUILDROOT_DEFCONFIG") or DEFAULT_BUILDROOT_DEFCONFIG
    paths = _defconfig_paths(sdk, defconfig)
    if not paths:
        raise PrepareError(f"Buildroot defconfig {defconfig} not found in the SDK")
    block = (
        image_dir / "buildroot.config"
    ).read_text() + f'BR2_ROOTFS_OVERLAY="{overlay_dest.resolve()}"\n'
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
        "--overlay-dest", type=Path, required=True, help="where to stage the overlay"
    )
    parser.add_argument(
        "--base-config", help="the file name of the LuckFox BoardConfig to start from"
    )
    args = parser.parse_args(argv)
    try:
        board = prepare(
            args.sdk,
            args.image_dir,
            args.bridge,
            args.keyring,
            args.label,
            args.overlay_dest,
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
