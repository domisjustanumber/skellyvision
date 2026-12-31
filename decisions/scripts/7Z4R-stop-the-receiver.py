"""python SCRIPT ADDRESS OUT : streams channels 0 to 2 and stops the receiver on purpose, then prints the lost images of each stop.

"reader" stops only the Python threads that take the images. "process" suspends the whole program, as a busy computer can do.
The USB camera gets a long exposure and the full gain, for large images. It needs `viva_genicam` with stream channels, and `psutil`.
"""
import json, subprocess, sys, threading, time
import psutil
import viva_genicam as vg
STOPS = [("none", 0), ("reader", .2), ("reader", 1), ("reader", 3), ("reader", 6), ("process", .2), ("process", 1)]
KEEP = ("frames_complete", "frames_backpressure", "frames_incomplete", "frames_missed", "packets_missing", "resend_recovered")
halt = threading.Event(); pause_until = [0.0]; stats = {}; missing = {}; age = {}
def read(ch, s):
    last, due = None, 0
    while not halt.is_set():
        if (w := pause_until[0] - time.monotonic()) > 0: time.sleep(w)
        if time.monotonic() >= due: due = time.monotonic() + .1; x = s.stats(); stats[ch] = {k: getattr(x, k) for k in KEEP}
        try: f = s.next_frame(timeout_ms=500)
        except vg.TransportError: continue
        if last is not None: missing[ch] = missing.get(ch, 0) + f.block_id - last - 1
        last = f.block_id
me = psutil.Process()
with vg.connect_gige(vg.discover_ip(sys.argv[1], timeout_ms=2000)) as cam:
    cam.set_enum("SourceSelector", "Source2"); cam.set("ExposureTime", "8000"); cam.set("Gain", "255")
    streams = {}
    for ch in range(3):
        cam.set_enum("SourceSelector", f"Source{ch}")
        streams[ch] = cam.stream(auto_packet_size=True, channel=ch); streams[ch].__enter__()
    threads = [threading.Thread(target=read, args=(c, s)) for c, s in streams.items()]
    [t.start() for t in threads]; time.sleep(3); rows = []
    for kind, length in STOPS:
        a, m, mem = {c: dict(v) for c, v in stats.items()}, dict(missing), me.memory_info().private
        if kind == "process":
            subprocess.run([sys.executable, "-c", f"import psutil,time; p=psutil.Process({me.pid}); p.suspend(); time.sleep({length}); p.resume()"])
        else: pause_until[0] = time.monotonic() + length; time.sleep(length)
        peak = me.memory_info().private; time.sleep(3)
        row = {"stop": kind, "s": length, "memory_mb": [round(mem / 1e6), round(peak / 1e6)]}
        for c in range(3): row[f"ch{c}"] = [missing.get(c, 0) - m.get(c, 0)] + [stats[c][k] - a[c][k] for k in KEEP]
        rows.append(row); print(json.dumps(row), flush=True)
    halt.set(); [t.join() for t in threads]
    for ch, s in streams.items():
        cam.set_enum("SourceSelector", f"Source{ch}"); s.__exit__(None, None, None)
    cam.set_enum("SourceSelector", "Source2"); cam.set("ExposureTime", "1000"); cam.set("Gain", "16")
json.dump({"columns": ["ids_missing", *KEEP], "rows": rows}, open(sys.argv[2], "w"), indent=1)
