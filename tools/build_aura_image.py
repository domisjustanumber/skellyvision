"""Build the LuckFox Aura image and its update bundle on this computer.

    python3 tools/build_aura_image.py --work FOLDER

The CI job `aura` of `.github/workflows/binaries.yml` runs this tool on GitHub. The steps:

1. Build the `gige-bridge` program for the Aura, or take the one of `--bridge`.
2. Make the build container, get the SDK and make the signing keys, when they are not there.
3. Prepare the SDK with `tools/aura_image.py`.
4. Build. The first build makes all parts. A later build makes only the parts whose files changed.
5. Check the image, sign the bundle, and put the files in `<work>/out/<label>`.

The work folder keeps the SDK, the downloads and the signing keys. It must be outside the repository.
The tool needs Linux with Docker, git and OpenSSL. On Windows, `tools/build-aura-image.cmd` runs it in
a container.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
import tomllib
import urllib.request
from pathlib import Path

import make_signing_keys
from aura_image import BOARD_CONFIG_NAME, PrepareError, find_sdk_root, parse_exports

ROOT = Path(__file__).resolve().parents[1]
IMAGE_DIR = Path("images/luckfox-aura")
BUILDROOT = parse_exports((ROOT / IMAGE_DIR / "board.mk").read_text())["BUILDROOT_VER"]
# The same values as in the CI job. A test compares them.
SDK_DRIVE_ID = "19QvPh0-wcTvsfIQ-_w8BF8mWZaa7mDas"
SDK_SHA256 = "b9a95edbd9b17efef477509926874b498549e9df2712a2bcd6bb60d6b3283b2c"
# The archive of the Buildroot version in board.mk. The SHA-256 is in its signed .sign file.
BUILDROOT_URL = "https://buildroot.org/downloads/{}.tar.gz"
BUILDROOT_SHA256 = "8e8004747786d7462516c84b710aec7190a0ca2a91d41253cb13413b4a08aaef"
# The encoder library, version 1.1.0. The SDK has 1.0.11.
MPP_URL = "https://github.com/rockchip-linux/mpp"
MPP_COMMIT = "c08762ebfadeb4e986d2fed993bc7a54862d3ebe"
BASE_CONFIG = "BoardConfig-EMMC-RK801-Luckfox_Aura-Buildroot.mk"
TARGET = "aarch64-unknown-linux-gnu"
GLIBC = "2.31"
CONTAINER = "aura-build"
PROGRAM_CONTAINER = "aura-program"
# Where the container sees the work folder. The SDK keeps this path in its build files.
MOUNT = Path("/mnt/aura")
FIRST_BUILD_GB = 60
LATER_BUILD_GB = 10

# The files that each part of the image is made from. A change in `all` builds all parts again.
PARTS = {
    "all": ["board.mk", "uboot-ab.config", "build-container", "../../tools/aura_image.py"],
    "kernel": ["kernel.config", "../../kernel", "../../tools/aura_kernel.py"],
    "rootfs": ["buildroot.config", "busybox.fragment", "users.txt"],
}
REQUIRED_FILES = [
    "sbin/tc",
    "usr/sbin/ethtool",
    "usr/sbin/ptp4l",
    "etc/init.d/S45fq-pacing",
    "etc/init.d/S60gige-bridge",
    "usr/bin/gige-bridge",
    "usr/bin/setpriv",
    "usr/bin/python3",
    "usr/sbin/iptables-restore",
    "etc/init.d/S20linkmount",
    "etc/init.d/S50usbdevice",
    "usr/bin/adbd",
    "usr/sbin/wpa_supplicant",
]


# Files outside /oem that must not be in the image: parts with no licence, and copies that hide the file
# that the image needs.
LEFT_OUT = [
    "usr/bin/rkwifi_server",
    "usr/lib/librkwifibt.so",
    "rockchip_test",
    "usr/bin/wpa_supplicant",
    "lib/libz.so.1",
    "lib/libcrypto.so.1.1",
    "usr/lib/libc.so.6",
    "bin/setpriv",
]


class BuildError(Exception):
    """The image cannot be built. The text tells what to do."""


def mount(source: Path, target: str | Path, read_only: bool = False) -> list[str]:
    """Return the Docker options that show a folder in a container.

    On Windows this tool runs in a container, and Docker does not know its paths. AURA_VOLUME is then
    the name of the Docker volume on MOUNT, and each folder is in it.
    """
    if volume := os.environ.get("AURA_VOLUME"):
        spec = f"type=volume,src={volume},dst={target}"
        if source != MOUNT:
            spec += f",volume-subpath={source.relative_to(MOUNT).as_posix()}"
    else:
        spec = f"type=bind,src={source},dst={target}"
    return ["--mount", spec + (",readonly" if read_only else "")]


def hash_paths(paths: list[Path]) -> str:
    """Return one hash of the names and the contents of the files and the folders."""
    digest = hashlib.sha256()
    for path in paths:
        files = sorted(path.rglob("*")) if path.is_dir() else [path]
        for file in files:
            if file.is_file():
                digest.update(f"{file.relative_to(path.parent).as_posix()}\0".encode())
                digest.update(hashlib.sha256(file.read_bytes()).digest())
    return digest.hexdigest()


def part_hashes(root: Path) -> dict[str, str]:
    """Return the hash of the files of each part, and the versions of the SDK and the encoder library."""
    hashes = {
        part: hash_paths([(root / IMAGE_DIR / name).resolve() for name in names])
        for part, names in PARTS.items()
    }
    return hashes | {"sdk": SDK_SHA256, "media": MPP_COMMIT}


def build_steps(old: dict[str, str] | None, new: dict[str, str]) -> list[str]:
    """Return the `build.sh` commands that bring a build with the hashes `old` to `new`."""
    if old is None or any(old.get(k) != new[k] for k in ("all", "sdk")):
        return ["all"]
    # `driver` builds the kernel and the drivers of the SDK. A driver loads only in its own kernel.
    steps = {"kernel": "driver", "media": "media", "rootfs": "rootfs"}
    changed = [step for part, step in steps.items() if old.get(part) != new[part]]
    # `firmware` packs the root file system, with the overlay and the program, in each build.
    return [*changed, "firmware"]


def release_label(version: str, commit: str, dirty: bool) -> str:
    """Return the label of the image, for example 0.1.0+gabc1234. `.dirty`: not a clean commit."""
    return f"{version}+g{commit}{'.dirty' if dirty else ''}"


def manifest(label: str, build: str) -> str:
    """Return the RAUC manifest of the bundle. A device compares its version and build time, which
    are signed, with its own (skellyvision-update)."""
    return (
        f"[update]\ncompatible=skellyvision-luckfox-aura-emmc\nversion={label}\nbuild={build}\n\n"
        "[bundle]\nformat=verity\n\n"
        "[image.rootfs]\nfilename=system.img\n\n"
        "[image.boot]\nfilename=boot.img\n"
    )


def listed_files(listing: str) -> set[str]:
    """Return the files, not the folders, of a listing of `unsquashfs -ll`."""
    return {
        line.split(" squashfs-root/", 1)[1].split(" -> ")[0]
        for line in listing.splitlines()
        if " squashfs-root/" in line and not line.startswith("d")
    }


def missing_files(listing: str, oem: list[str]) -> list[str]:
    """Return the required files that the image does not have."""
    have = listed_files(listing)
    return [name for name in [*REQUIRED_FILES, *(f"oem/{f}" for f in oem)] if name not in have]


def extra_files(listing: str, oem: list[str]) -> list[str]:
    """Return the files that the image must not have. Their licence does not permit a copy, or the
    bridge does not need them."""
    allowed = {f"oem/{f}" for f in oem}
    return sorted(
        name
        for name in listed_files(listing)
        if (name.startswith("oem/") and name not in allowed)
        or any(name == f or name.startswith(f"{f}/") for f in LEFT_OUT)
    )


def wrong_drivers(root: Path, release: str) -> list[str]:
    """Return the drivers of the extracted image that the kernel `release` does not load."""
    mark = f"vermagic={release} ".encode()
    return sorted(p.name for p in root.rglob("*.ko") if mark not in p.read_bytes())


def file_sha256(path: Path) -> str:
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def say(text: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {text}", flush=True)


def run(command: list[str | Path], **options) -> subprocess.CompletedProcess[str]:
    """Run a command. A failure stops the build."""
    try:
        return subprocess.run([str(c) for c in command], check=True, text=True, **options)
    except FileNotFoundError:
        raise BuildError(f"{command[0]} is not installed") from None
    except subprocess.CalledProcessError as error:
        raise BuildError(f"{command[0]} failed with code {error.returncode}") from None


def git(*args: str) -> str:
    return run(["git", "-C", ROOT, *args], stdout=subprocess.PIPE).stdout.strip()


class Builder:
    def __init__(self, work: Path, keys: Path, label: str, build_time: str) -> None:
        self.work, self.keys, self.label = work, keys, label
        self.build_time = build_time
        self.logs = work / "logs"

    def inside(self, path: Path) -> Path:
        """Return the path in the container of a path in the work folder."""
        return MOUNT / path.relative_to(self.work)

    def container(self, *command: str | Path, cwd: Path | None = None, **options):
        """Run a command in the build container, as this user."""
        docker: list[str | Path] = ["docker", "run", "--rm", "--init"]
        for name, value in [
            ("HOME", MOUNT / "home"),
            ("BR2_DL_DIR", MOUNT / "br-dl"),
            ("LABEL", self.label),
        ]:
            docker += ["-e", f"{name}={value}"]
        docker += mount(self.work, MOUNT) + mount(ROOT, "/repo", read_only=True)
        docker += [*mount(self.keys, "/keys", read_only=True), "-w", cwd or MOUNT]
        return run([*docker, CONTAINER, *command], **options)

    def logged(self, name: str, *command: str | Path, cwd: Path | None = None) -> None:
        """Run a long command in the container, with its output in a log file."""
        log = self.logs / f"{name}.log"
        say(f"{name}: the output goes to {log}")
        with log.open("w") as out:
            try:
                self.container(*command, cwd=cwd, stdout=out, stderr=subprocess.STDOUT)
            except BuildError as error:
                tail = log.read_text(errors="replace").splitlines()[-25:]
                raise BuildError("\n".join([*tail, f"{name}: {error}. See {log}"])) from None

    def make_container(self) -> None:
        say("Make the build container")
        ids = [f"--build-arg=UID={os.getuid()}", f"--build-arg=GID={os.getgid()}"]
        folder = ROOT / IMAGE_DIR / "build-container"
        run(["docker", "build", "-q", "-t", CONTAINER, *ids, folder], stdout=subprocess.DEVNULL)

    @property
    def root(self) -> str:
        """The name of the certificate that the device trusts. An older key folder has one
        certificate, which signs for itself."""
        return "root.pem" if (self.keys / "root.pem").is_file() else "cert.pem"

    def make_keys(self) -> None:
        key, cert = self.keys / "key.pem", self.keys / "cert.pem"
        try:
            if not key.is_file() and not cert.is_file():
                say(f"Make development keys in {self.keys}. Keep them: a device takes only their bundles")
                make_signing_keys.make(self.keys, "development")
            elif not (key.is_file() and cert.is_file()):
                raise BuildError(f"{self.keys} must have key.pem and cert.pem, or none of them")
            elif self.root == "root.pem":
                make_signing_keys.check(self.keys)
        except make_signing_keys.KeyToolError as error:
            raise BuildError(f"{self.keys}: {error}") from None

    def get_sdk(self) -> Path:
        """Return the SDK folder. Download and extract it when it is not there."""
        sdk, done = self.work / "sdk", self.work / "sdk.done"
        if not done.is_file():
            archive = self.work / "dl" / "sdk.tar.gz"
            if not archive.is_file():
                say("Download the SDK")
                tool = ROOT / "tools" / "fetch_drive_file.py"
                archive.parent.mkdir(exist_ok=True)
                run([sys.executable, tool, SDK_DRIVE_ID, archive, "--sha256", SDK_SHA256])
            if file_sha256(archive) != SDK_SHA256:
                raise BuildError(f"{archive} is not the SDK of this build. Delete it, and start again")
            if sdk.exists():
                raise BuildError(f"{sdk} is not complete. Delete it, and start again")
            say("Extract the SDK")
            sdk.mkdir()
            self.container("tar", "-xzf", self.inside(archive), "-C", self.inside(sdk))
            # The archive holds only the repo mirror. The sources come from it, with no network.
            mirror = next(sdk.glob("**/.repo"), None)
            if mirror is None:
                raise BuildError("the SDK archive has no .repo folder")
            self.logged(
                "sdk-sync",
                "bash",
                "-euc",
                'git config --global user.name "SkellyVision build"; '
                "git config --global user.email build@invalid; "
                "git config --global color.ui false; "
                'python2 .repo/repo/repo sync -l -j"$(nproc)"',
                cwd=self.inside(mirror.parent),
            )
            done.touch()
        return find_sdk_root(sdk)

    def get_buildroot(self, sdk: Path) -> None:
        """Put the archive of the Buildroot version in the SDK. The SDK extracts it."""
        archive = sdk / "sysdrv/tools/board/buildroot" / f"{BUILDROOT}.tar.gz"
        if archive.is_file() and file_sha256(archive) == BUILDROOT_SHA256:
            return
        say(f"Download {BUILDROOT}")
        part = archive.with_suffix(".part")
        try:
            with urllib.request.urlopen(BUILDROOT_URL.format(BUILDROOT), timeout=60) as source:
                with part.open("wb") as out:
                    shutil.copyfileobj(source, out)
        except OSError as error:
            raise BuildError(f"no download of {BUILDROOT}: {error}") from None
        if file_sha256(part) != BUILDROOT_SHA256:
            raise BuildError(f"{part} does not have the SHA-256 of {BUILDROOT}")
        part.replace(archive)

    def get_kernel(self, sdk: Path) -> None:
        """Put the kernel of this image in the SDK, when it is not there."""
        command = ["python3", "tools/aura_kernel.py", "--sdk", self.inside(sdk), "--work", MOUNT]
        self.logged("kernel-source", *command, cwd=Path("/repo"))

    def get_mpp(self, sdk: Path) -> None:
        """Put the source of the encoder library in the SDK, when it is not there."""
        mark = sdk / "media/mpp/.skellyvision-mpp"
        if mark.is_file() and mark.read_text() == MPP_COMMIT:
            return
        # The SDK builds the library only when `out` is not there.
        script = (
            "rm -rf mpp out build; git init -q mpp; cd mpp; "
            f"git fetch -q --depth=1 {MPP_URL} {MPP_COMMIT}; git checkout -q FETCH_HEAD"
        )
        self.logged("mpp-source", "bash", "-euc", script, cwd=self.inside(mark.parent))
        mark.write_text(MPP_COMMIT)

    def prepare(self, sdk: Path, bridge: Path) -> None:
        say("Prepare the SDK")
        program = self.work / "gige-bridge"
        if bridge.resolve() != program:
            shutil.copy2(bridge, program)
        self.container(
            *["python3", "tools/aura_image.py", "--sdk", self.inside(sdk)],
            *["--bridge", self.inside(program), "--keyring", f"/keys/{self.root}"],
            *["--label", self.label, "--build-time", self.build_time],
            *["--base-config", BASE_CONFIG],
            cwd=Path("/repo"),
            stdout=subprocess.DEVNULL,
        )
        board = next((sdk / "project" / "cfg").rglob(BOARD_CONFIG_NAME))
        # The menu of build.sh makes this link.
        link = sdk / ".BoardConfig.mk"
        link.unlink(missing_ok=True)
        link.symlink_to(board.relative_to(sdk))
        # The cmake of the SDK has no Templates folder, and CPack needs it.
        copy = (
            "for s in tools/linux/cmake/share/cmake-*; do "
            '[[ -d "$s" && ! -d "$s/Templates" ]] || continue; '
            'cp -r /usr/share/cmake-*/Templates "$s/"; done'
        )
        self.container("bash", "-euc", copy, cwd=self.inside(sdk))

    def build(self, sdk: Path, full: bool) -> None:
        stamp = self.work / "built.json"
        new = part_hashes(ROOT)
        old = json.loads(stamp.read_text()) if stamp.is_file() and not full else None
        steps = build_steps(old, new)
        stamp.unlink(missing_ok=True)
        if "rootfs" in steps:
            # Buildroot does not build a package again when its options change, and it keeps the files
            # of a package that is no longer there.
            output = sdk / "sysdrv/source/buildroot" / BUILDROOT / "output"
            self.container("rm", "-rf", self.inside(output))
        for step in steps:
            self.logged(f"build-{step}", "nice", "./build.sh", step, cwd=self.inside(sdk))
        # A zero misc partition clears the A/B state that an earlier image left on the device.
        with (sdk / "output/image/misc.img").open("wb") as misc:
            misc.truncate(1 << 20)
        self.logged("build-updateimg", "./build.sh", "updateimg", cwd=self.inside(sdk))
        stamp.write_text(json.dumps(new))

    def stale_files(self, root: Path) -> list[str]:
        """Return which of the label, the program and the certificate the extracted image does not
        have as in this build. A device with an old certificate refuses the bundle."""
        wanted = {
            "label": ("etc/skellyvision-release", f"{self.label}\n{self.build_time}\n".encode()),
            "program": ("usr/bin/gige-bridge", (self.work / "gige-bridge").read_bytes()),
            "certificate": ("etc/rauc/keyring.pem", (self.keys / self.root).read_bytes()),
        }
        return [
            name
            for name, (path, data) in wanted.items()
            if not (root / path).is_file() or (root / path).read_bytes() != data
        ]

    def check(self, sdk: Path) -> None:
        say("Check the image")
        source, image = sdk / "sysdrv/source", ROOT / IMAGE_DIR
        buildroot = source / "buildroot" / BUILDROOT / ".config"
        uboot = next((source / "uboot").glob("*/.config"), "no-config")
        kernel = source / "objs_kernel/.config"
        config = [sys.executable, ROOT / "tools/check_image_config.py"]
        run([*config, image / "kernel.config", kernel])
        run([*config, ROOT / "kernel/config/csi.config", kernel])
        run([*config, image / "buildroot.config", buildroot])
        try:
            run([*config, image / "uboot-ab.config", uboot])
        except BuildError:
            say("WARNING: the U-Boot config does not have each line of uboot-ab.config")
        system = self.inside(sdk / "output/image/system.img")

        def listing(option: str) -> str:
            command = ["unsquashfs", option, system]
            return self.container(*command, stdout=subprocess.PIPE).stdout

        files_of_image, oem = listing("-ll"), (image / "oem-files.txt").read_text().split()
        if missing := missing_files(files_of_image, oem):
            raise BuildError(f"the image does not have {', '.join(missing)}")
        if extra := extra_files(files_of_image, oem):
            raise BuildError(f"the image must not have {', '.join(extra[:10])}")
        owners, files = self.work / "owners.txt", self.work / "rootfs-check"
        owners.write_text(listing("-lln"))
        shutil.rmtree(files, ignore_errors=True)
        unpack = ["unsquashfs", "-q", "-n", "-no-xattrs", "-d", self.inside(files), system]
        self.container(*unpack, stdout=subprocess.DEVNULL)
        tool = ROOT / "tools/check_image_rootfs.py"
        run([sys.executable, tool, owners, files, image / "overlay"])
        release = (source / "objs_kernel/include/config/kernel.release").read_text().strip()
        if wrong := wrong_drivers(files, release):
            raise BuildError(f"not made for the kernel {release}: {', '.join(wrong)}")
        if stale := self.stale_files(files):
            raise BuildError(f"the image does not have the {' and the '.join(stale)} of this build")
        shutil.rmtree(files)

    def package(self, sdk: Path) -> Path:
        say("Sign the bundle")
        rauc = sdk / "sysdrv/source/buildroot" / BUILDROOT / "output/host/bin/rauc"
        if not rauc.is_file():
            raise BuildError("the SDK has no rauc program")
        images, folder = sdk / "output/image", self.work / "bundle"
        bundle = self.work / "bundle.raucb"
        shutil.rmtree(folder, ignore_errors=True)
        bundle.unlink(missing_ok=True)
        folder.mkdir()
        for name in ("system.img", "boot.img"):
            shutil.copy2(images / name, folder)
        (folder / "manifest.raucm").write_text(manifest(self.label, self.build_time))
        program, target = self.inside(rauc), self.inside(bundle)
        sign = ["--cert", "/keys/cert.pem", "--key", "/keys/key.pem"]
        quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
        self.container(program, "bundle", *sign, self.inside(folder), target, **quiet)
        self.container(program, "info", "--keyring", f"/keys/{self.root}", target, **quiet)
        out = self.work / "out" / self.label
        out.mkdir(parents=True, exist_ok=True)
        shutil.copy2(images / "update.img", out)
        shutil.copy2(bundle, out)
        lines = []
        for name in ("update.img", "bundle.raucb"):
            lines.append(f"{file_sha256(out / name)}  {name}\n")
        (out / "SHA256SUMS").write_text("".join(lines))
        # A device reads this file to find a new bundle.
        offer = {
            "version": self.label,
            "build": self.build_time,
            "sha256": file_sha256(out / "bundle.raucb"),
            "size": (out / "bundle.raucb").stat().st_size,
        }
        (out / "update.json").write_text(json.dumps(offer) + "\n")
        shutil.rmtree(folder)
        bundle.unlink()
        return out


def build_program(work: Path) -> Path:
    """Build the program for the Aura in its own container, and return its path."""
    say("Build gige-bridge for the Aura")
    folder = ROOT / IMAGE_DIR / "program-container"
    run(["docker", "build", "-q", "-t", PROGRAM_CONTAINER, folder], stdout=subprocess.DEVNULL)
    made = work / "program"
    made.mkdir(exist_ok=True)
    docker = ["docker", "run", "--rm", "--init", "--user", f"{os.getuid()}:{os.getgid()}"]
    for name in ("HOME", "CARGO_HOME", "CARGO_TARGET_DIR", "XDG_CACHE_HOME"):
        docker += ["-e", f"{name}=/work/{name.lower()}"]
    docker += mount(made, "/work") + mount(ROOT, "/repo", read_only=True)
    docker += ["-w", "/repo", PROGRAM_CONTAINER]
    cargo = ["cargo", "zigbuild", "--release", "--locked", "--features", "rockchip"]
    run([*docker, *cargo, "--target", f"{TARGET}.{GLIBC}"])
    return made / "cargo_target_dir" / TARGET / "release" / "gige-bridge"


def ignores_case(folder: Path) -> bool:
    """Return whether the file system of the folder takes `a` and `A` as one name."""
    probe = folder / "case-probe"
    probe.touch()
    try:
        return (folder / "CASE-PROBE").exists()
    finally:
        probe.unlink()


def check_computer(work: Path) -> None:
    """Stop early when the computer cannot build the image."""
    if work.is_relative_to(ROOT):
        raise BuildError("the work folder must be outside the repository")
    # A folder of Windows also has no Linux file modes.
    if ignores_case(work) or (ROOT / "readme.md").exists():
        raise BuildError(
            "the repository and the work folder must be on a Linux file system. On Windows, use "
            "tools/build-aura-image.cmd"
        )
    if shutil.which("docker") is None:
        raise BuildError("docker is not installed")
    info = subprocess.run(["docker", "info"], capture_output=True, check=False)
    if info.returncode != 0:
        raise BuildError("this user cannot use docker. Is the user in the group docker?")
    need = LATER_BUILD_GB if (work / "sdk.done").is_file() else FIRST_BUILD_GB
    free = shutil.disk_usage(work).free // 10**9
    if free < need:
        raise BuildError(f"{work} has {free} GB of free space. The build needs {need} GB")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--work", type=Path, required=True, help="the work folder, 60 GB")
    parser.add_argument("--bridge", type=Path, help="an aarch64 gige-bridge program to use")
    parser.add_argument("--keys", type=Path, help="key.pem, cert.pem and root.pem (default: <work>/keys)")
    parser.add_argument("--label", help="the label of the image (default: version and commit)")
    parser.add_argument("--full", action="store_true", help="build all parts again")
    args = parser.parse_args(argv)
    work = args.work.resolve()
    try:
        work.mkdir(parents=True, exist_ok=True)
        check_computer(work)
        version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
        label = args.label or release_label(
            version, git("rev-parse", "--short=7", "HEAD"), bool(git("status", "--porcelain"))
        )
        say(f"Build the image {label}")
        bridge = args.bridge or build_program(work)
        if not bridge.is_file():
            raise BuildError(f"{bridge} is not a file")
        build_time = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
        builder = Builder(work, (args.keys or work / "keys").resolve(), label, build_time)
        for name in ("home", "br-dl", "ccache", "logs"):
            (work / name).mkdir(exist_ok=True)
        cache = work / "home" / ".buildroot-ccache"
        if not cache.is_symlink() and not cache.exists():
            cache.symlink_to("../ccache")
        builder.make_container()
        builder.make_keys()
        sdk = builder.get_sdk()
        builder.get_buildroot(sdk)
        builder.get_kernel(sdk)
        builder.get_mpp(sdk)
        builder.prepare(sdk, bridge)
        builder.build(sdk, args.full)
        builder.check(sdk)
        out = builder.package(sdk)
    except (BuildError, PrepareError) as error:
        print(f"build_aura_image: {error}", file=sys.stderr)
        return 1
    say(f"Done. The image and the bundle are in {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
