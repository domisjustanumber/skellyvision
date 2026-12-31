"""Receive channels 0 to 2 of a bridge at the same time, and count the losses of the network and of the source.

    python SCRIPT ADDRESS SECONDS OUT_PREFIX

Each file goes to disk while the run goes on, so a stopped run still has its result. `OUT_PREFIX.board` gets one line each
minute with the state of the board; BOARD_KEY is the SSH key file. It needs `viva_genicam` with stream channels, and `psutil`. `OUT_PREFIX.sec` gets one line each second,
`OUT_PREFIX.events` one line for each fault, `OUT_PREFIX.pc` the load of this computer, and `OUT_PREFIX.json`
the totals. A missing block ID is a loss of the network or of this computer. A long step of the device
time stamp with no missing block ID is a loss before the network. The USB camera gets a long exposure and
the full gain, for large images.
"""

import json, os, statistics, subprocess, sys, threading, time

import psutil
import viva_genicam as vg

address, seconds, out = sys.argv[1], float(sys.argv[2]), sys.argv[3]
FIELDS = ("frames_complete", "frames_incomplete", "frames_missed", "frames_backpressure", "frames_unsupported", "frames_lost",
          "packets_missing", "resend_requested", "resend_recovered", "resend_unavailable")
CHUNK_TIMESTAMP = 0xB000_0002  # an H.264 leader has no time stamp
found = {}
events = open(out + ".events", "w", 1)
stop = threading.Event()


def read(ch, s, tick_hz):
    n = found[ch] = {"frames": 0, "id_missing": 0, "source_missing": 0, "timeouts": 0, "error": ""}
    last, steps, period, due = None, [], None, 0
    try:
        while True:
            # `stats()` fails while another thread waits in `next_frame()`, so this thread reads the counters.
            if time.monotonic() >= due or stop.is_set():
                due, x = time.monotonic() + 1, s.stats()
                n["stats"], n["mbps"] = {k: getattr(x, k) for k in FIELDS}, round(x.avg_mbps, 1)
            if stop.is_set():
                break
            try:
                f = s.next_frame(timeout_ms=1000)
            except vg.TransportError as e:
                if "timeout" not in str(e):
                    raise
                n["timeouts"] += 1
                events.write(f"{time.time():.3f} ch{ch} no image for 1 s\n")
                continue
            if f is None:
                raise RuntimeError("the stream ended")
            n["frames"] += 1
            now = (f.block_id, int.from_bytes(f.chunks[CHUNK_TIMESTAMP], "big") / tick_hz)
            if last:
                ids, step = now[0] - last[0] - 1, now[1] - last[1]
                if ids > 0:
                    n["id_missing"] += ids
                    events.write(f"{time.time():.3f} ch{ch} id_missing={ids} step_ms={step * 1e3:.2f}\n")
                elif period and step > 1.5 * period:
                    n["source_missing"] += round(step / period) - 1
                    events.write(f"{time.time():.3f} ch{ch} source_missing={round(step / period) - 1} step_ms={step * 1e3:.2f}\n")
                elif period is None:
                    steps.append(step)
                    if len(steps) == 300:
                        period = statistics.median(steps)
                        n["period_ms"] = round(period * 1e3, 4)
            last = now
    except Exception as e:
        n["error"] = repr(e)
        events.write(f"{time.time():.3f} ch{ch} {e!r}\n")


def computer():
    """Each 10 s: the load of this computer, and the processes that used the most of it."""
    before = {}
    with open(out + ".pc", "w", 1) as f:
        while not stop.wait(10):
            now = {}
            for p in psutil.process_iter(["pid", "name", "cpu_times"]):
                if t := p.info["cpu_times"]:
                    now[p.info["pid"], p.info["name"]] = t.user + t.system
            used = sorted(((v - before.get(k, v), k[1]) for k, v in now.items()), reverse=True)[:8]
            row = {"t": time.time(), "cpu": psutil.cpu_percent(), "core_max": max(psutil.cpu_percent(percpu=True))}
            f.write(json.dumps(row | {"cores_used": [[n, round(v / 10, 2)] for v, n in used if v > 0.5]}) + "\n")
            before = now


BOARD = """
import glob,json,os,time
while True:
    p=os.popen("pidof gige-bridge").read().split(); rss=[l.split()[1] for l in open(f"/proc/{p[0]}/status") if l.startswith("VmRSS")] if p else 0
    print(json.dumps({"up":float(open("/proc/uptime").read().split()[0]),"pid":p,"rss_kb":rss,"heat":max(int(open(z).read()) for z in glob.glob("/sys/class/thermal/thermal_zone*/temp"))/1000,
      "free_kb":next(int(l.split()[1]) for l in open("/proc/meminfo") if l.startswith("MemAvail")),"load":os.getloadavg()[0],
      "tx":{k:int(open("/sys/class/net/eth0/statistics/"+k).read()) for k in ("tx_packets","tx_dropped","tx_errors")}}),flush=True)
    time.sleep(60)
"""


def board():
    """Each minute one line from the board. The connection opens again when it breaks."""
    with open(out + ".board", "w", 1) as f:
        while not stop.is_set():
            p = subprocess.Popen(["ssh", "-i", os.environ["BOARD_KEY"], "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "root@" + address, "python3", "-"],
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            helper.append(p)
            p.stdin.write(BOARD); p.stdin.close()
            for line in p.stdout:
                f.write(f"{time.time():.0f} {line}")
            f.write(f"{time.time():.0f} connection closed\n")
            stop.wait(30)


helper = []
if sys.platform == "win32":  # keep this computer awake while the run goes on
    import ctypes
    ctypes.windll.kernel32.SetThreadExecutionState(0x80000001)
with vg.connect_gige(vg.discover_ip(address, timeout_ms=2000)) as cam:
    cam.set_enum("SourceSelector", "Source2")
    for name, high in (("ExposureTime", 8000.0), ("Gain", 255.0)):
        try:
            cam.set(name, str(high))
        except Exception as e:
            print(name, e)
    try:
        hz = cam.get_integer("GevTimestampTickFrequency")
    except Exception:
        hz = 1_000_000_000
    print("tick", hz)
    streams = {}
    for ch in range(3):
        cam.set_enum("SourceSelector", f"Source{ch}")
        cam.configure_chunks(["Timestamp"])
        streams[ch] = cam.stream(auto_packet_size=True, channel=ch)
        streams[ch].__enter__()
    threads = [threading.Thread(target=read, args=(ch, s, hz)) for ch, s in streams.items()]
    threads.append(threading.Thread(target=computer))
    threading.Thread(target=board, daemon=True).start()
    for t in threads:
        t.start()
    end = time.monotonic() + seconds
    try:
        with open(out + ".sec", "w", 1) as f:
            while time.monotonic() < end and any(t.is_alive() for t in threads[:3]):
                time.sleep(1)
                row = {f"ch{c}": [n["frames"], n["id_missing"], n["source_missing"], n["timeouts"], *n.get("stats", {}).values()] for c, n in sorted(found.items())}
                f.write(json.dumps({"t": time.time()} | row) + "\n")
    finally:
        stop.set()
        [p.kill() for p in helper]
    for t in threads:
        t.join()
    report = {f"ch{c}": n for c, n in sorted(found.items())}
    for ch, s in streams.items():
        cam.set_enum("SourceSelector", f"Source{ch}")
        s.__exit__(None, None, None)
with open(out + ".json", "w") as f:
    json.dump(report, f, indent=1)
print(json.dumps(report))
