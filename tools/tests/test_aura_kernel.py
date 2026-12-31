"""The tool that makes the kernel source of the LuckFox Aura image, with small kernels."""

from __future__ import annotations

import subprocess
from pathlib import Path

import aura_kernel as ak
import pytest


def _git(repo: Path, *args: str) -> str:
    command = ["git", "-c", "user.name=t", "-c", "user.email=t@invalid", "-c", "core.autocrlf=false"]
    return subprocess.run(
        [*command, *args], cwd=repo, check=True, capture_output=True, text=True
    ).stdout.strip()


def _commit(repo: Path, files: dict[str, str]) -> str:
    """Commit exactly these files, with no parent."""
    _git(repo, "read-tree", "--empty")
    for name, text in files.items():
        (repo / name).write_text(text, newline="\n")
        _git(repo, "add", "-f", name)
        (repo / name).unlink()  # A new git does not merge over a file that is not tracked.
    return _git(repo, "commit-tree", _git(repo, "write-tree"), "-m", "x")


def test_a_clash_takes_the_rockchip_file_and_then_the_patch(tmp_path: Path) -> None:
    repo = tmp_path / "git"
    repo.mkdir()
    _git(repo, "init", "-q")
    _git(repo, "config", "core.autocrlf", "false")
    old = _commit(repo, {"clash.c": "a\n", "fix.c": "1\n2\n3\n4\n5\n", "gone.c": "a\n"})
    new = _commit(repo, {"clash.c": "b\n", "fix.c": "1\n2\n3\n4\nfixed\n", "gone.c": "b\n"})
    base = _commit(repo, {"clash.c": "rockchip\n", "fix.c": "rockchip\n2\n3\n4\n5\n"})
    want = {"clash.c": "rockchip, b\n", "fix.c": "rockchip\n2\n3\n4\nfixed\n"}
    patch = tmp_path / "clashes.patch"
    patch.write_text(
        "--- a/clash.c\n+++ b/clash.c\n@@ -1 +1 @@\n-rockchip\n+rockchip, b\n", newline="\n"
    )
    tree = ak.merge(repo, base, old, new, patch)
    assert _git(repo, "ls-tree", "--name-only", tree).split() == sorted(want)
    for name, text in want.items():
        assert _git(repo, "show", f"{tree}:{name}") == text.strip()


WIFI_OLD = """
#if LINUX_VERSION_CODE >= KERNEL_VERSION(3, 17, 0)
static int skw_cfg80211_tdls_mgmt(struct wiphy *wiphy, struct net_device *dev,
\t\t\tconst u8 *peer, u8 action, u8 token, u16 status,
\t\t\tu32 peer_capability, bool initiator,
\t\t\tconst u8 *ies, size_t ies_len)
{
"""


@pytest.fixture
def sdk(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    sdk = tmp_path / "sdk"
    kernel = sdk / "sysdrv/source/kernel"
    for name in ("arch/arm64/configs", "arch/arm64/boot/dts/rockchip"):
        (kernel / name).mkdir(parents=True)
    (kernel / "arch/arm64/configs/rv1126b_luckfox_defconfig").write_text("config")
    (kernel / "arch/arm64/boot/dts/rockchip/rv1126b-luckfox-aura.dts").write_text("board")
    (kernel / ".scmversion").touch()
    (kernel / "Makefile").write_text("6.1.141")
    (sdk / "sysdrv/source/objs_kernel").mkdir()
    driver = sdk / ak.WIFI_DRIVER / ak.WIFI_FILE
    driver.parent.mkdir(parents=True)
    # The other functions of the driver have a `link_id` before the change too.
    driver.write_text("int link_id, u8 key_idx, bool pairwise,\n" + WIFI_OLD, newline="\n")

    def make_source(_repo: Path, target: Path) -> None:
        for name in ("arch/arm64/configs", "arch/arm64/boot/dts/rockchip"):
            (target / name).mkdir(parents=True)
        (target / "Makefile").write_text("6.1.197")

    monkeypatch.setattr(ak, "make_source", make_source)
    return sdk


def test_the_new_kernel_has_the_board_files_and_the_old_one_stays(sdk: Path, tmp_path: Path) -> None:
    kernel = sdk / "sysdrv/source/kernel"
    assert ak.update(sdk, tmp_path)
    assert (kernel / "Makefile").read_text() == "6.1.197"
    assert (kernel / "arch/arm64/boot/dts/rockchip/rv1126b-luckfox-aura.dts").read_text() == "board"
    assert (tmp_path / "kernel-luckfox/Makefile").read_text() == "6.1.141"
    assert not (sdk / "sysdrv/source/objs_kernel").exists()
    driver = (sdk / ak.WIFI_DRIVER / ak.WIFI_FILE).read_text()
    assert "const u8 *peer, int link_id, u8 action" in driver
    assert not ak.update(sdk, tmp_path)
    # A changed patch makes the source again, and does not lose the kernel of the SDK.
    (kernel / ak.STAMP).write_text("other")
    assert ak.update(sdk, tmp_path)
    assert (tmp_path / "kernel-luckfox/Makefile").read_text() == "6.1.141"
    assert (sdk / ak.WIFI_DRIVER / ak.WIFI_FILE).read_text() == driver


def test_a_missing_board_file_leaves_no_half_kernel(sdk: Path, tmp_path: Path) -> None:
    (sdk / "sysdrv/source/kernel/.scmversion").unlink()
    with pytest.raises(ak.KernelError, match="scmversion"):
        ak.update(sdk, tmp_path)
    assert not (sdk / "sysdrv/source/kernel" / ak.STAMP).exists()
