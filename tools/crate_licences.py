"""Write the licence texts of the crates that are in the `gige-bridge` program.

    python3 tools/crate_licences.py --target TARGET [--features LIST] OUTPUT

The licences of the crates ask that their text goes with the program. The job for each target in
`.github/workflows/binaries.yml` runs this tool and puts the file in the archive.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

LICENCE_FILE = re.compile(
    r"(licen[cs]e|copying|notice|copyright|unlicense)", re.IGNORECASE
)


def crates_in_program(metadata: dict) -> list[dict]:
    """Return the other packages that the root package needs to run, sorted by name and version.

    Build scripts and tests are not in the program. A procedural macro is in the list, because its
    output can be in the program.
    """
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    seen, queue = {root}, [root]
    while queue:
        for dep in nodes[queue.pop()]["deps"]:
            is_normal = any(k["kind"] is None for k in dep["dep_kinds"])
            if is_normal and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                queue.append(dep["pkg"])
    found = [p for p in metadata["packages"] if p["id"] in seen - {root}]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def licence_files(package: dict) -> list[Path]:
    """Return the licence files at the top of the crate, or the one that its manifest names."""
    folder = Path(package["manifest_path"]).parent
    files = [
        f for f in folder.iterdir() if f.is_file() and LICENCE_FILE.match(f.name)
    ]
    named = package.get("license_file")
    if named and (folder / named).is_file():
        files.append(folder / named)
    return sorted({f.resolve() for f in files})


def render(packages: list[dict]) -> str:
    """Return the text of the file. A text that more than one crate has is there one time."""
    texts: dict[str, list[str]] = {}
    lines = ["The gige-bridge program contains these crates:", ""]
    for p in packages:
        title = f"{p['name']} {p['version']}"
        files = licence_files(p)
        note = "" if files else " (the crate has no licence file)"
        lines.append(f"- {title}: {p['license'] or 'see its text'}{note}")
        if p["repository"]:
            lines.append(f"  {p['repository']}")
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").strip()
            texts.setdefault(text, []).append(title)
    for text, titles in texts.items():
        lines += ["", "=" * 80, ", ".join(dict.fromkeys(titles)), "=" * 80, "", text]
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--target", required=True)
    parser.add_argument("--features", default="")
    parser.add_argument("output", type=Path)
    args = parser.parse_args(argv)
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"]
        + ["--filter-platform", args.target, "--features", args.features],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    packages = crates_in_program(json.loads(out))
    args.output.write_text(render(packages), encoding="utf-8", newline="\n")
    print(f"{args.output}: {len(packages)} crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
