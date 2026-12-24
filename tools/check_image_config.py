"""Check that a build kept each line of a Kconfig fragment.

Kconfig drops a symbol of a fragment when a dependency of the symbol is not set or when the symbol
does not exist. It prints no error. The CI job `aura` of `.github/workflows/binaries.yml` runs this
tool after the build, with a fragment of `images/luckfox-aura/` and the final `.config`.

- A line `NAME=value` must be in the final `.config` with the same value.
- A line `# NAME is not set` means that the final `.config` must not set NAME.
- When the fragment has two lines for one symbol, the later line wins.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

_SET = re.compile(r"^([A-Za-z0-9_]+)=(.*?)\s*$")
_NOT_SET = re.compile(r"^# ([A-Za-z0-9_]+) is not set\s*$")


def parse_config(text: str) -> dict[str, str | None]:
    """Return the value of each symbol. A symbol that is not set has the value None."""
    values: dict[str, str | None] = {}
    for line in text.splitlines():
        if match := _SET.match(line):
            values[match.group(1)] = match.group(2)
        elif match := _NOT_SET.match(line):
            values[match.group(1)] = None
    return values


def lost_lines(fragment: str, final: str) -> list[str]:
    """Return one message for each symbol of `fragment` that `final` does not have."""
    actual = parse_config(final)
    return [
        f"{name}: the fragment has {wanted or 'not set'}, "
        f"the final .config has {actual.get(name) or 'not set'}"
        for name, wanted in parse_config(fragment).items()
        if actual.get(name) != wanted
    ]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("fragment", type=Path)
    parser.add_argument("final", type=Path, help="the .config that the build used")
    args = parser.parse_args(argv)
    try:
        fragment, final = args.fragment.read_text(), args.final.read_text()
    except OSError as error:
        print(f"check_image_config: {error}", file=sys.stderr)
        return 1
    lost = lost_lines(fragment, final)
    for message in lost:
        print(f"check_image_config: {args.fragment.name}: {message}", file=sys.stderr)
    if not lost:
        print(f"{args.fragment.name}: {args.final} has each symbol")
    return 1 if lost else 0


if __name__ == "__main__":
    sys.exit(main())
