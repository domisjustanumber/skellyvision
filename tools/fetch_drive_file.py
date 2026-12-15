"""Download one public Google Drive file and check its SHA-256.

The CI job `aura` of `.github/workflows/binaries.yml` uses this tool to get the LuckFox Aura SDK.
Google Drive does not send a large file at once. It sends an HTML page that says that it cannot scan
the file for viruses, with a form. This tool reads the hidden fields of that form and asks again
with them. When Drive sends a page that has no form, for example "Quota exceeded", the tool stops
and shows the text of that page.

The tool writes to a temporary file next to the output, and moves it into position only when the
SHA-256 is correct.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import http.cookiejar
import re
import sys
import urllib.parse
import urllib.request
from pathlib import Path

BASE = "https://drive.usercontent.google.com/download"
CHUNK = 1 << 20
# A Drive file ID has only these characters.
ID_RE = re.compile(r"^[A-Za-z0-9_-]{10,}$")
INPUT_RE = re.compile(r"<input\b[^>]*>", re.IGNORECASE)
ATTR_RE = re.compile(r'\b(name|value|type)\s*=\s*"([^"]*)"', re.IGNORECASE)
TAG_RE = re.compile(r"<[^>]+>")
SPACE_RE = re.compile(r"\s+")


class DriveError(Exception):
    """Drive did not send the file."""


def form_fields(page: str) -> dict[str, str]:
    """Return the name and value of each hidden input on a Drive page."""
    fields: dict[str, str] = {}
    for tag in INPUT_RE.findall(page):
        attrs = {k.lower(): html.unescape(v) for k, v in ATTR_RE.findall(tag)}
        if attrs.get("type", "").lower() == "hidden" and attrs.get("name"):
            fields[attrs["name"]] = attrs.get("value", "")
    return fields


def page_text(page: str, limit: int = 600) -> str:
    """Return the visible text of an HTML page, cut to `limit` characters."""
    without_code = re.sub(
        r"<(script|style)\b.*?</\1>", " ", page, flags=re.IGNORECASE | re.DOTALL
    )
    text = SPACE_RE.sub(" ", html.unescape(TAG_RE.sub(" ", without_code))).strip()
    return text[:limit]


def confirm_url(file_id: str, fields: dict[str, str]) -> str:
    """Return the URL that asks Drive again with the fields of its form."""
    query = dict(fields)
    query["id"] = file_id
    query.setdefault("export", "download")
    query.setdefault("confirm", "t")
    return f"{BASE}?{urllib.parse.urlencode(query)}"


def _is_html(content_type: str, first: bytes) -> bool:
    if "text/html" in content_type.lower():
        return True
    head = first.lstrip()[:15].lower()
    return head.startswith((b"<!doctype html", b"<html"))


def _save(response, first: bytes, out: Path) -> str:
    digest = hashlib.sha256()
    total = 0
    with out.open("wb") as f:
        chunk = first
        while chunk:
            f.write(chunk)
            digest.update(chunk)
            total += len(chunk)
            chunk = response.read(CHUNK)
    print(f"Downloaded {total} bytes")
    return digest.hexdigest()


def fetch(file_id: str, out: Path, sha256: str, opener=None) -> None:
    """Download `file_id` to `out` and check that its SHA-256 is `sha256`."""
    if not ID_RE.match(file_id):
        raise DriveError(f"{file_id!r} is not a Drive file ID")
    if opener is None:
        opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar())
        )
    partial = out.with_name(out.name + ".part")
    url = f"{BASE}?{urllib.parse.urlencode({'id': file_id, 'export': 'download'})}"
    for attempt in (1, 2):
        with opener.open(url, timeout=120) as response:
            first = response.read(CHUNK)
            if not _is_html(response.headers.get("Content-Type", ""), first):
                actual = _save(response, first, partial)
                break
            page = (first + response.read()).decode("utf-8", errors="replace")
        fields = form_fields(page)
        if attempt == 2 or not fields:
            raise DriveError(f"Drive sent a page, not the file: {page_text(page)}")
        print("Drive sent its confirm page. Asking again with its form fields.")
        url = confirm_url(file_id, fields)
    if actual != sha256.lower():
        partial.unlink(missing_ok=True)
        raise DriveError(f"SHA-256 is {actual}, not {sha256}")
    partial.replace(out)
    print(f"SHA-256 is correct: {actual}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("file_id", help="the ID of the public Drive file")
    parser.add_argument("out", type=Path, help="the file to write")
    parser.add_argument(
        "--sha256", required=True, help="the expected SHA-256 of the file"
    )
    args = parser.parse_args(argv)
    try:
        fetch(args.file_id, args.out, args.sha256)
    except DriveError as exc:
        print(f"::error::{exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
