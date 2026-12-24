"""Check the root file system of the LuckFox Aura image against the overlay of this repository.

Usage: `python3 tools/check_image_rootfs.py <listing> <root> <overlay>`

- `<listing>` is the output of `unsquashfs -lln` for the image. Each file must have the owner and the
  group 0. The root file system is read-only, so the device cannot correct an owner.
- `<root>` is the extracted image. Each file of `<overlay>` must be there with the same contents. A
  step of the SDK can replace a file of the overlay.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

_ENTRY = re.compile(r"^[-a-z][-rwxsStT]{9}\S*\s+(\d+)/(\d+)\s.*?(squashfs-root\S*)")


def wrong_owners(listing: str) -> list[str]:
    """Return the paths with an owner or a group that is not root."""
    entries = [m for m in map(_ENTRY.match, listing.splitlines()) if m]
    if not entries:
        raise ValueError("the listing has no files: use unsquashfs -lln")
    return [m[3] for m in entries if (m[1], m[2]) != ("0", "0")]


def changed_files(root: Path, overlay: Path) -> list[str]:
    """Return the overlay files that the image does not have, or has with other contents."""
    files = sorted(p for p in overlay.rglob("*") if p.is_file())
    if not files:
        raise ValueError(f"no files in {overlay}")
    bad = []
    for path in files:
        name = path.relative_to(overlay)
        image = root / name
        if not image.is_file() or image.read_bytes() != path.read_bytes():
            bad.append(str(name))
    return bad


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    owners = wrong_owners(Path(argv[0]).read_text())
    changed = changed_files(Path(argv[1]), Path(argv[2]))
    if owners:
        print(f"{len(owners)} files do not have the owner root: {owners[:5]}")
    for name in changed:
        print(f"the image does not have /{name} of the overlay")
    if not owners and not changed:
        print("the image has each file of the overlay, and root owns each file")
    return 1 if owners or changed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
