"""Send made-up JPEG images from an Aura at a high rate, and count the lost images at each end.

    python SCRIPT ADDRESS PROGRAM SECONDS MBPS...        (BOARD_KEY is the SSH key file, CHANNELS is 1 to 4, default 3;
                                                          LIMIT is the throughput limit in Mbit/s, default 990)

PROGRAM is the path of a folder on the board with a `gige-bridge` program. For each value of MBPS, the script writes images of
random bytes in `/tmp` of the board and starts the program with them as cameras of 120 fps. MBPS is the sum of all channels,
with no headers. It needs `viva_genicam`. HOST_KEY_ALIAS is the name of the board in `known_hosts`, when
that is not ADDRESS. In Git Bash, set MSYS_NO_PATHCONV=1. At the end, the board runs its own program again.
"""
import json, os, subprocess, sys, threading, time
import viva_genicam as vg

address, folder, seconds, rates = sys.argv[1], sys.argv[2], float(sys.argv[3]), [int(x) for x in sys.argv[4:]]
CHANNELS = range(int(os.environ.get("CHANNELS", "3")))
LIMIT = os.environ.get("LIMIT", "990")
SSH = ["ssh", "-i", os.environ["BOARD_KEY"], "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
       "-o", "HostKeyAlias=" + os.environ.get("HOST_KEY_ALIAS", address), "root@" + address]
# A start of a JPEG file with a size of 1280x800. The bridge does not decode the rest.
HEAD = "ffd8ffc00011080320050003012200021101031101"
START = r'''
import os, subprocess
d = "/tmp/made-up"; os.makedirs(d, exist_ok=True); os.chmod(d, 0o755)
head = bytes.fromhex("%s")
for i in range(4):
    p = f"{d}/{i}.jpg"; open(p, "wb").write(head + os.urandom(%d - len(head))); os.chmod(p, 0o644)
c = 'interface = "eth0"\nthroughput_limit_mbps = %s\n'
for i in range(%d):
    c += f'[[camera]]\nchannel = {i}\nreplay = "{d}"\nreplay_rates = [120.0]\nfps = 120\n'
open(d + "/bridge.toml", "w").write(c); os.chmod(d + "/bridge.toml", 0o644)
e = dict(os.environ, BRIDGE_PROGRAM="%s/gige-bridge", BRIDGE_CONFIG=d + "/bridge.toml")
subprocess.run(["/etc/init.d/S60gige-bridge", "restart"], env=e, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
'''
LOAD = r'''
import glob, json, os, time
pid = os.popen("pidof gige-bridge").read().split()[0]
def threads():
    r = {}
    for p in glob.glob(f"/proc/{pid}/task/*/stat"):
        v = open(p).read().rsplit(")", 1); r[v[0].split("(", 1)[1]] = sum(map(int, v[1].split()[11:13]))
    return r
a = threads(); t = time.time(); time.sleep(%f); b = threads(); t = time.time() - t
print(json.dumps({k: round((b[k] - a.get(k, 0)) / t) for k in sorted(b) if k.startswith("gvsp")}))
'''


def board(program):
    return subprocess.run(SSH + ["python3", "-"], input=program, text=True, check=True, capture_output=True).stdout


def read(s, n, stop):
    last = None
    while not stop.is_set():
        try:
            f = s.next_frame(timeout_ms=1000)
        except vg.TransportError as e:
            n["error"] = str(e)
            continue
        if last is not None:
            n["lost"] += max(0, f.block_id - last - 1)
        last = f.block_id
        n["images"] += 1
        n["bytes"] += len(f.payload())


def dropped(cam):
    r = []
    for c in CHANNELS:
        cam.set_enum("SourceSelector", f"Source{c}")
        r.append(cam.get_integer("BridgeFramesDropped"))
    return r


def run(mbps):
    board(START % (HEAD, mbps * 1e6 / 8 / len(CHANNELS) / 120, LIMIT, len(CHANNELS), folder))
    time.sleep(6)
    with vg.connect_gige(vg.discover_ip(address, timeout_ms=4000)) as cam:
        streams, stop = [], threading.Event()
        found = [{"images": 0, "bytes": 0, "lost": 0, "error": ""} for _ in CHANNELS]
        for c in CHANNELS:
            cam.set_enum("SourceSelector", f"Source{c}")
            streams.append(cam.stream(auto_packet_size=True, channel=c))
            streams[c].__enter__()
        packet = cam.get("GevSCPSPacketSize")
        threads = [threading.Thread(daemon=True, target=read, args=(s, n, stop)) for s, n in zip(streams, found)]
        [t.start() for t in threads]
        time.sleep(2)
        for n in found:
            n.update(images=0, bytes=0, lost=0)
        before, t = dropped(cam), time.monotonic()
        load = json.loads(board(LOAD % seconds))
        t, after = time.monotonic() - t, dropped(cam)
        stop.set()
        [x.join(5) for x in threads]
        for c in CHANNELS:
            cam.set_enum("SourceSelector", f"Source{c}")
            streams[c].__exit__(None, None, None)
    print(f"want {mbps} | got {sum(n['bytes'] for n in found) * 8e-6 / t:.0f} Mbit/s | packet {packet} | images {[n['images'] for n in found]}"
          f" | lost {[n['lost'] for n in found]} | the bridge dropped {[b - a for a, b in zip(before, after)]} | % of a core {load}"
          f" | {[n['error'] for n in found if n['error']]}", flush=True)


try:
    for m in rates:
        run(m)
finally:
    board('import subprocess as s; s.run("rm -rf /tmp/made-up; /etc/init.d/S60gige-bridge restart >/dev/null 2>&1", shell=True)')
