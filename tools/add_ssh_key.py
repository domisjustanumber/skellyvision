"""Give a LuckFox Aura on the USB-C cable an SSH key, so that it takes a login over the network.

    uv run --no-sync python tools/add_ssh_key.py ~/.ssh/id_ed25519.pub

The image has no key, and SSH takes no password. This tool writes the public key to
`/userdata/etc/ssh/authorized_keys` with adb. An update keeps the key, and a full flash removes it. A
second run changes nothing. The tool opens only a file with the name `*.pub`.

The tool needs the program adb of Google.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

KEY = re.compile(
    r"((?:sk-)?(?:ssh|ecdsa)-[a-z0-9@.-]+) ([A-Za-z0-9+/]{40,}={0,3})(?: .*)?"
)
NO_ADB = """there is no program adb. On Windows, install it and open a new terminal:
    winget install --id Google.PlatformTools
Or give its path with --adb."""
# adbd of the Aura does not give the exit code of a command, so the last line tells the result. The
# folder comes from the first start (S49ssh-host-keys). A file with no last line end gets one first.
SCRIPT = """
f=/userdata/etc/ssh/authorized_keys
if [ ! -f /etc/skellyvision-release ] || [ ! -d /userdata/etc/ssh ]; then echo result=other
elif grep -qF '{data}' $f 2>/dev/null; then chmod 600 $f && echo result=there
else
  if [ -s $f ] && [ -n "$(tail -c 1 $f)" ]; then echo >>$f; fi
  echo '{kind} {data}' >>$f && chmod 600 $f && sync && echo result=added
fi
"""
RESULTS = {
    "added": "The Aura has the key now.",
    "there": "The Aura had this key already.",
}


class AddError(Exception):
    """The key is not on the Aura. The text tells what to do."""


def public_key(path: Path) -> tuple[str, str]:
    """Return the type and the data of the key, with no comment."""
    if path.suffix != ".pub":
        raise AddError(f"{path.name} is not a public key: give the file that ends with .pub")
    try:
        match = KEY.fullmatch(path.read_text().strip())
    except (OSError, UnicodeDecodeError) as error:
        raise AddError(f"cannot read {path}: {error}") from None
    if not match:
        raise AddError(f"{path} does not hold one OpenSSH public key")
    return match[1], match[2]


def add_key(adb: str, key: tuple[str, str]) -> str:
    """Write the key to the one device on the USB cable. Return the text for the user."""
    script = SCRIPT.format(kind=key[0], data=key[1])
    # -d: only a device on USB.
    done = subprocess.run(
        [adb, "-d", "shell", script], capture_output=True, text=True, timeout=60, check=False
    )
    result = re.search(r"^result=(\w+)", done.stdout, re.MULTILINE)
    if result and result[1] in RESULTS:
        return RESULTS[result[1]]
    if result:
        raise AddError("the USB device is not an Aura with the SkellyVision image, or did not start")
    raise AddError(f"adb failed: {(done.stderr or done.stdout).strip() or 'no answer'}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("key", type=Path, help="the public key, a file *.pub")
    parser.add_argument("--adb", help="the path of the program adb")
    args = parser.parse_args(argv)
    try:
        key = public_key(args.key.expanduser())
        adb = args.adb or shutil.which("adb")
        if adb is None:
            raise AddError(NO_ADB)
        print(add_key(adb, key))
    except (AddError, OSError, subprocess.TimeoutExpired) as error:
        print(f"add_ssh_key: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
