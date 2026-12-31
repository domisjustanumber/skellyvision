"""Put the kernel of the LuckFox Aura image in the SDK (ADR-A1P4).

    python3 tools/aura_kernel.py --sdk FOLDER --work FOLDER

The SDK has an old kernel. This tool replaces it with the kernel of Rockchip, with the later fixes of
kernel.org:

1. Fetch the Rockchip kernel and two versions of the stable kernel. A commit ID gives the exact source.
2. Merge the changes between the two stable versions into the Rockchip kernel. Where they clash, take the
   Rockchip file, and then apply `kernel/update/clashes.patch`.
3. Stop when the result is not the source that was tested (`TREE`).
4. Copy the board files of LuckFox, and change the Wi-Fi driver of the SDK for the new kernel.

It runs in the build container, because the result of a merge can change with the version of git. The
kernel of the SDK stays in `<work>/kernel-luckfox`.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
from pathlib import Path

PATCHES = Path(__file__).resolve().parents[1] / "kernel" / "update"
ROCKCHIP_URL = "https://github.com/rockchip-linux/kernel"
STABLE_URL = "https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git"
# The branch develop-6.1 of Rockchip. It has the stable version 6.1.172.
ROCKCHIP = "77168c8d5ab82399f65a80e9f807b50ba37cf483"
STABLE_OLD = "ad16b162f21d970235ced0c7e36e960c227317e8"  # v6.1.172
STABLE_NEW = "711867e49b17461b56324210dc09b65cd7417bb8"  # v6.1.197
TREE = "a26cab5b377a750efd99b8417f42daeeb0cf2a12"
BOARD_FILES = [
    "arch/arm64/boot/dts/rockchip/rv1126b-luckfox-aura*",
    "arch/arm64/configs/rv1126b_luckfox_defconfig",
    # An empty file: the version of the kernel then has no part from git.
    ".scmversion",
]
WIFI_DRIVER = "sysdrv/drv_ko/wifi/vs6621"
WIFI_FILE = "drivers/swt6621s_wifi/skw_cfg80211.c"
STAMP = ".skellyvision-kernel"


class KernelError(Exception):
    """The kernel source cannot be made."""


def run(*command: str | Path, cwd: Path, ok: tuple[int, ...] = (0,)) -> str:
    done = subprocess.run([str(c) for c in command], cwd=cwd, stdout=subprocess.PIPE, check=False)
    if done.returncode not in ok:
        raise KernelError(f"{command[0]} {command[1]} failed with code {done.returncode}")
    return done.stdout.decode(errors="surrogateescape")


def merge(repo: Path, base: str, old: str, new: str, patch: Path) -> str:
    """Merge the changes from `old` to `new` into `base`. Return the ID of the resulting tree."""
    run("git", "checkout", "-q", "-f", base, cwd=repo)
    # Code 1: some files clash.
    merging = ["-c", "merge.renames=false", "merge-recursive", old, "--", base, new]
    run("git", *merging, cwd=repo, ok=(0, 1))
    names = run("git", "diff", "--name-only", "--diff-filter=U", "-z", cwd=repo)
    for name in filter(None, names.split("\0")):
        if run("git", "ls-tree", base, "--", name, cwd=repo):
            run("git", "checkout", "-q", base, "--", name, cwd=repo)
        else:
            run("git", "rm", "-q", "-f", "--", name, cwd=repo)
    run("git", "apply", "--index", patch, cwd=repo)
    return run("git", "write-tree", cwd=repo).strip()


def make_source(repo: Path, target: Path) -> None:
    """Fetch and merge the kernel in `repo`, and put its files in the new folder `target`."""
    shutil.rmtree(repo, ignore_errors=True)
    repo.mkdir(parents=True)
    run("git", "init", "-q", cwd=repo)
    for url, commit in [(ROCKCHIP_URL, ROCKCHIP), (STABLE_URL, STABLE_OLD), (STABLE_URL, STABLE_NEW)]:
        print(f"fetch {commit} from {url}", flush=True)
        run("git", "fetch", "-q", "--depth=1", url, commit, cwd=repo)
    tree = merge(repo, ROCKCHIP, STABLE_OLD, STABLE_NEW, PATCHES / "clashes.patch")
    if tree != TREE:
        raise KernelError(f"the merged kernel is {tree}, not the tested one {TREE}")
    target.mkdir()
    archive = repo.with_suffix(".tar")
    run("git", "archive", "-o", archive, tree, cwd=repo)
    run("tar", "-xf", archive, "-C", target, cwd=repo)
    archive.unlink()
    shutil.rmtree(repo)


def stamp() -> str:
    """Return a text that changes when this tool would make a different kernel source."""
    files = [Path(__file__), *sorted(PATCHES.glob("*.patch"))]
    return hashlib.sha256(b"".join(f.read_bytes() for f in files)).hexdigest()


def patch_wifi_driver(driver: Path) -> None:
    """Change the Wi-Fi driver for the new kernel, when that is not done."""
    patch = PATCHES / "wifi-driver.patch"
    added = [line[1:] for line in patch.read_text().splitlines() if line.startswith("+\t")]
    if not all(line in (driver / WIFI_FILE).read_text(errors="replace") for line in added):
        run("patch", "-p1", "-s", "-i", patch, cwd=driver)


def update(sdk: Path, work: Path) -> bool:
    """Replace the kernel of the SDK. Return whether it was necessary."""
    kernel, original = sdk / "sysdrv/source/kernel", work / "kernel-luckfox"
    mark = kernel / STAMP
    if mark.is_file() and mark.read_text() == stamp():
        return False
    fresh = work / "kernel-new"
    shutil.rmtree(fresh, ignore_errors=True)
    make_source(work / "kernel-git", fresh)
    if not original.exists():
        # A rename, not a copy: a stop here leaves the kernel of the SDK whole in one of the places.
        kernel.rename(original)
    for pattern in BOARD_FILES:
        found = list(original.glob(pattern))
        if not found:
            raise KernelError(f"the kernel of the SDK has no {pattern}")
        for file in found:
            shutil.copy2(file, fresh / file.relative_to(original))
    patch_wifi_driver(sdk / WIFI_DRIVER)
    (fresh / STAMP).write_text(stamp())
    shutil.rmtree(kernel, ignore_errors=True)
    fresh.rename(kernel)
    # Objects of the old kernel.
    shutil.rmtree(kernel.parent / "objs_kernel", ignore_errors=True)
    return True


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sdk", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        changed = update(args.sdk, args.work)
    except KernelError as error:
        print(f"aura_kernel: {error}", file=sys.stderr)
        return 1
    print("the kernel of the SDK is new" if changed else "the kernel of the SDK is up to date")
    return 0


if __name__ == "__main__":
    sys.exit(main())
