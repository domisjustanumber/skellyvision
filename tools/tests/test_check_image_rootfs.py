"""The check of the root file system of the LuckFox Aura image."""

from __future__ import annotations

from pathlib import Path

import check_image_rootfs as cr
import pytest

LISTING = """drwxr-xr-x 0/0                 160 2026-12-22 03:50 squashfs-root
-rwxr-xr-x 0/0                 514 2026-12-22 03:50 squashfs-root/etc/init.d/S21appinit
lrwxrwxrwx 0/0                   7 2026-12-22 03:17 squashfs-root/bin/su -> busybox
"""


def _trees(tmp_path: Path, text: str) -> tuple[Path, Path]:
    for name, content in (("overlay", "ours\n"), ("root", text)):
        file = tmp_path / name / "etc" / "init.d" / "S21appinit"
        file.parent.mkdir(parents=True)
        file.write_text(content)
    return tmp_path / "root", tmp_path / "overlay"


def test_a_good_image_passes(tmp_path: Path) -> None:
    root, overlay = _trees(tmp_path, "ours\n")
    listing = tmp_path / "listing.txt"
    listing.write_text(LISTING)
    assert cr.main([str(listing), str(root), str(overlay)]) == 0


def test_a_file_that_the_sdk_replaced_fails(tmp_path: Path) -> None:
    root, overlay = _trees(tmp_path, "the LuckFox script\n")
    assert cr.changed_files(root, overlay) == ["etc/init.d/S21appinit"]
    listing = tmp_path / "listing.txt"
    listing.write_text(LISTING)
    assert cr.main([str(listing), str(root), str(overlay)]) == 1


def test_a_missing_file_fails(tmp_path: Path) -> None:
    root, overlay = _trees(tmp_path, "ours\n")
    (root / "etc" / "init.d" / "S21appinit").unlink()
    assert cr.changed_files(root, overlay) == ["etc/init.d/S21appinit"]


def test_an_owner_that_is_not_root_fails() -> None:
    assert cr.wrong_owners(LISTING) == []
    bad = LISTING + "drwxr-xr-x 1000/1000   3 2026-12-22 03:37 squashfs-root/var/empty\n"
    assert cr.wrong_owners(bad) == ["squashfs-root/var/empty"]


def test_a_listing_with_names_is_an_error() -> None:
    with pytest.raises(ValueError, match="unsquashfs -lln"):
        cr.wrong_owners(LISTING.replace("0/0", "root/root"))
