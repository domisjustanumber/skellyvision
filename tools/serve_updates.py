"""Give the newest local build of the LuckFox Aura image to the devices of the network.

    uv run --no-sync python tools/serve_updates.py [--folder ../aura-out]

`tools/build-aura-image.cmd` writes each build in its own folder of `aura-out`, with a file
`update.json`. This server has two files only: `update.json` and `bundle.raucb` of the build with the
latest build time. It has no other path, because the folder also holds the signing key. It answers
the broadcast of a device that looks for updates (`skellyvision-update` in the image).

The firewall of the computer must let the port in, UDP and TCP. Steps: images/luckfox-aura/README.md
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import socket
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# The same values as in skellyvision-update. A test compares them.
PORT = 8477
QUESTION, ANSWER = b"skellyvision-update?", b"skellyvision-update!"


def newest_build(folder: Path) -> Path | None:
    """Return the folder of the build with the latest build time. A build that is not complete does
    not count."""
    builds = []
    for path in folder.glob("*/update.json"):
        try:
            offer = json.loads(path.read_text())
            if (path.parent / "bundle.raucb").stat().st_size == offer["size"]:
                builds.append((offer["build"], path.parent))
        except (OSError, ValueError, KeyError, TypeError):
            continue
    return max(builds, default=(None, None))[1]


class Handler(BaseHTTPRequestHandler):
    folder: Path

    def do_GET(self) -> None:
        name = self.path.removeprefix("/")
        build = newest_build(self.folder) if name in ("update.json", "bundle.raucb") else None
        if build is None:
            self.send_error(404)
            return
        with (build / name).open("rb") as file:
            self.send_response(200)
            self.send_header("Content-Length", str(os.fstat(file.fileno()).st_size))
            self.end_headers()
            shutil.copyfileobj(file, self.wfile)


class Server(ThreadingHTTPServer):
    # On Windows this option lets a second server take the same port with no error.
    allow_reuse_address = os.name != "nt"


def answer_devices(sock: socket.socket) -> None:
    """Answer each device that asks for a computer with updates."""
    while True:
        try:
            question, device = sock.recvfrom(64)
            if question == QUESTION:
                sock.sendto(ANSWER, device)
        except OSError:
            if sock.fileno() < 0:
                return
            # Windows reports here that a device closed its port.


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    default = Path(__file__).resolve().parents[2] / "aura-out"
    parser.add_argument("--folder", type=Path, default=default, help="the folder with the builds")
    folder = parser.parse_args(argv).folder
    build = newest_build(folder)
    print(f"Newest build in {folder}: {build.name if build else 'none'}", flush=True)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("", PORT))
    threading.Thread(target=answer_devices, args=(sock,), daemon=True).start()
    server = Server(("", PORT), type("Handler", (Handler,), {"folder": folder}))
    print(f"Devices can get updates on port {PORT}. Stop with Ctrl+C.", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
