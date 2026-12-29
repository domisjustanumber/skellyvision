"""Count what one camera loses on its way to the bridge, with no network. It runs on the board.

    python3 SCRIPT usb|csi VIDEO_NODE SECONDS OUT_PREFIX
    python3 SCRIPT system SECONDS OUT_PREFIX

Set the format and the rate first, with `v4l2-ctl`. The buffer counts are those of the bridge: 8 for USB,
4 for CSI. `OUT_PREFIX.sec` gets one line each second, `OUT_PREFIX.events` one line for each fault, and
`OUT_PREFIX.json` the totals. The time in each file is CLOCK_MONOTONIC in seconds.

- gap: images missing from the V4L2 sequence number.
- skip: images missing by the driver time stamps, with no gap in the sequence number. The USB driver
  counts the images that arrive, so an image that the camera never sent leaves no gap. The time of two
  steps decides, because one late time stamp makes one long step and then one short step.
- error: images with V4L2_BUF_FLAG_ERROR. The USB driver drops these itself unless `nodrop` is 1.
- damaged: a JPEG with no start, no end, a wrong marker or a wrong number of restart markers.
- late: the time from the driver time stamp to the program is more than its median plus half a period
  plus 1 ms. The driver takes the time stamp at the start of an image, so the median holds the transfer
  time. The USB driver gives the data in steps of 4 ms (32 packets), so a normal image is 0 or 4 ms
  after the median. The 1 ms keeps these out. `delay_ms` in the totals counts each whole millisecond.
"""

import collections, ctypes, fcntl, json, mmap, os, re, select, statistics, struct, sys, time

MAX_EVENTS = 20000
SLACK_S = 0.001
BAD_MARKER = re.compile(rb"\xff+[^\x00\xd0-\xd7\xff]")
RESTARTS = [bytes((0xFF, 0xD0 + i)) for i in range(8)]


def iowr(nr, size, rw=3):
    return rw << 30 | size << 16 | ord("V") << 8 | nr


def jpeg_fault(d):
    """The reason why the JPEG is damaged, or None."""
    if d[:2] != b"\xff\xd8":
        return "no start"
    d = d.rstrip(b"\x00")
    if d[-2:] != b"\xff\xd9":
        return "no end"
    i, interval, mcus = 2, 0, 0
    while True:
        if i + 4 > len(d) or d[i] != 0xFF:
            return "bad header"
        m, n = d[i + 1], int.from_bytes(d[i + 2 : i + 4], "big")
        if m == 0xDD:
            interval = int.from_bytes(d[i + 4 : i + 6], "big")
        if m == 0xC0:
            h, w = struct.unpack(">HH", d[i + 5 : i + 9])
            hv = [(b >> 4, b & 15) for b in d[i + 11 : i + 10 + 3 * d[i + 9] : 3]]
            one = len(hv) == 1
            mw, mh = (8, 8) if one else (8 * max(a for a, _ in hv), 8 * max(b for _, b in hv))
            mcus = -(-w // mw) * -(-h // mh)
        i += 2 + n
        if m == 0xDA:
            break
    if not mcus:
        return "no size"
    got = sum(d.count(m, i) for m in RESTARTS) if interval else 0
    # The counts are fast. The search is too slow for each image at 120 fps.
    if d.count(b"\xff", i, len(d) - 2) != d.count(b"\xff\x00", i) + got and BAD_MARKER.search(d, i, len(d) - 2):
        return "marker in the data"
    if interval:
        want = -(-mcus // interval) - 1
        if got != want:
            return f"{got} of {want} restart markers"
    return None


class Queue:
    """The V4L2 capture queue of a node, with buffers of the driver (64-bit Linux)."""

    def __init__(self, node, multiplanar, count):
        self.fd = os.open(node, os.O_RDWR | os.O_NONBLOCK)
        self.typ, self.mp = (9, True) if multiplanar else (1, False)
        self.plane = ctypes.create_string_buffer(64)
        req = bytearray(struct.pack("<5I", count, self.typ, 1, 0, 0))
        fcntl.ioctl(self.fd, iowr(8, 20), req)
        self.maps = []
        for i in range(struct.unpack_from("<I", req)[0]):
            b = self.call(9, i)
            if self.mp:
                length, off = struct.unpack_from("<II", self.plane, 4)
            else:
                off, length = struct.unpack_from("<I", b, 64)[0], struct.unpack_from("<I", b, 72)[0]
            self.maps.append(mmap.mmap(self.fd, length, offset=off))
            self.call(15, i)
        fcntl.ioctl(self.fd, iowr(18, 4, 1), struct.pack("<I", self.typ))

    def call(self, nr, index=0):
        b = bytearray(88)
        struct.pack_into("<II", b, 0, index, self.typ)
        struct.pack_into("<I", b, 60, 1)
        if self.mp:
            struct.pack_into("<Q", b, 64, ctypes.addressof(self.plane))
            struct.pack_into("<I", b, 72, 1)
        fcntl.ioctl(self.fd, iowr(nr, 88), b)
        return b


def camera(kind, node, seconds, out):
    q = Queue(node, kind == "csi", 4 if kind == "csi" else 8)
    poll = select.poll()
    poll.register(q.fd, select.POLLIN)
    clock = time.CLOCK_BOOTTIME if kind == "csi" else time.CLOCK_MONOTONIC
    total = collections.Counter()
    sec = collections.Counter()
    reasons = collections.Counter()
    sizes, delays, steps = [], collections.deque(maxlen=120), collections.deque(maxlen=1200)
    size_min, size_max, size_sum, worst, worst_step = 1 << 30, 0, 0, 0.0, 0.0
    median = period = None
    last_seq = last_ts = before_ts = None
    histogram = collections.Counter()
    f_sec, f_ev = open(out + ".sec", "w", 1), open(out + ".events", "w", 1)
    f_sec.write("t frames gap skip error damaged late stall mean_bytes median_delay_ms max_delay_ms\n")
    start = time.monotonic()
    tick, sec_worst = start + 1, 0.0

    def event(what, seq, more):
        sec[what] += 1
        if sum(total.values()) - total["frames"] < MAX_EVENTS:
            f_ev.write(f"{time.monotonic():.4f} {what} seq={seq} {more}\n")

    while time.monotonic() - start < seconds:
        if not poll.poll(1000):
            event("stall", last_seq, "no image for 1 s")
        else:
            try:
                b = q.call(17)
            except BlockingIOError:
                continue
            now = time.clock_gettime(clock)
            index, _, used, flags = struct.unpack_from("<4I", b)
            s, us = struct.unpack_from("<qq", b, 24)
            seq = struct.unpack_from("<I", b, 56)[0]
            ts = s + us / 1e6
            data = q.maps[index][:used] if kind == "usb" else b""
            q.call(15, index)
            sec["frames"] += 1
            delay = now - ts
            if flags & 0x40:
                event("error", seq, f"bytes={used}")
            elif kind == "usb" and (why := jpeg_fault(data)):
                reasons[why.split(" of ")[0] if " of " not in why else "restart markers"] += 1
                event("damaged", seq, f"bytes={used} {why}")
            if last_seq is not None:
                gap = (seq - last_seq - 1) & 0xFFFFFFFF
                step = ts - last_ts
                if gap:
                    event("gap", seq, f"missing={gap} step_ms={step * 1e3:.2f}")
                    sec["gap"] += gap - 1
                elif period and before_ts and (n := round((ts - before_ts) / period) - 2) > 0:
                    event("skip", seq, f"missing={n} two_steps_ms={(ts - before_ts) * 1e3:.2f}")
                    sec["skip"] += n - 1
                    before_ts = None
                else:
                    steps.append(step)
                    worst_step = max(worst_step, step if period else 0)
                    before_ts = last_ts
                if gap:
                    before_ts = None
            if median is not None and delay > median + period / 2 + SLACK_S:
                event("late", seq, f"delay_ms={delay * 1e3:.2f} median_ms={median * 1e3:.2f}")
            last_seq, last_ts = seq, ts
            delays.append(delay)
            histogram[int(delay * 1e3)] += 1
            sec_worst = max(sec_worst, delay)
            sizes.append(used)
        if time.monotonic() >= tick:
            if len(delays) > 60 and len(steps) > 60:
                median, period = statistics.median(delays), statistics.fmean(steps)
            n = max(sec["frames"], 1)
            f_sec.write(
                f"{tick:.0f} {sec['frames']} {sec['gap']} {sec['skip']} {sec['error']} {sec['damaged']} "
                f"{sec['late']} {sec['stall']} {sum(sizes) // n} {(median or 0) * 1e3:.2f} {sec_worst * 1e3:.2f}\n"
            )
            if sizes:
                size_min, size_max = min(size_min, *sizes), max(size_max, *sizes)
                size_sum += sum(sizes)
            total.update(sec)
            sec.clear()
            sizes.clear()
            worst, sec_worst, tick = max(worst, sec_worst), 0.0, tick + 1
    elapsed = time.monotonic() - start
    total.update(sec)
    names = ("frames", "gap", "skip", "error", "damaged", "late", "stall")
    report = {"node": node, "seconds": round(elapsed, 1), **{k: total[k] for k in names}}
    report |= {
        "fps": round(total["frames"] / elapsed, 3),
        "period_ms": round((period or 0) * 1e3, 4),
        "longest_step_without_loss_ms": round(worst_step * 1e3, 2),
        "median_delay_ms": round((median or 0) * 1e3, 2),
        "max_delay_ms": round(worst * 1e3, 2),
        "bytes_min": size_min,
        "bytes_mean": size_sum // max(total["frames"], 1),
        "bytes_max": size_max,
        "damage": dict(reasons),
        "delay_ms": dict(sorted(histogram.items())),
    }
    with open(out + ".json", "w") as f:
        json.dump(report, f, indent=1)
    print(json.dumps(report))


def system(seconds, out):
    """Each second: heat, memory, load, and the interrupts and processes that did something."""

    # A kernel worker changes its name, so the process ID is the key.
    names = {}

    def interrupts():
        r = {}
        with open("/proc/interrupts") as f:
            cpus = len(f.readline().split())
            for line in f:
                p = line.split()
                n = [int(x) for x in p[1 : 1 + cpus] if x.isdigit()]
                r[p[0].rstrip(":") + "/" + (p[-1] if len(p) > 1 + cpus else "")] = sum(n)
        return r

    def processes():
        r = {}
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                with open(f"/proc/{pid}/stat") as f:
                    a, b = f.read().rsplit(")", 1)
            except OSError:
                continue
            p = b.split()
            names[pid] = a.split("(", 1)[1]
            r[pid] = int(p[11]) + int(p[12])
        return r

    def cpu():
        with open("/proc/stat") as f:
            return [[int(x) for x in f.readline().split()[1:9]] for _ in range(5)]

    def delta(a, b):
        d = {k: v - a.get(k, 0) for k, v in b.items()}
        return {k: v for k, v in sorted(d.items(), key=lambda x: -x[1]) if v > 0}

    old, end = (interrupts(), processes(), cpu()), time.monotonic() + seconds
    with open(out + ".sys", "w", 1) as f:
        while (t := time.monotonic()) < end:
            time.sleep(1 - t % 1)
            new = (interrupts(), processes(), cpu())
            busy = []
            for a, b in zip(old[2], new[2]):
                d = [y - x for x, y in zip(a, b)]
                busy.append(round(100 * (1 - (d[3] + d[4]) / max(sum(d), 1)), 1))
            with open("/proc/meminfo") as m:
                mem = {x.split(":")[0]: int(x.split()[1]) for x in m}
            with open("/sys/class/thermal/thermal_zone0/temp") as m:
                heat = int(m.read()) / 1000
            row = {"t": round(time.monotonic(), 2), "heat": heat, "free_mb": mem["MemAvailable"] // 1024}
            row |= {"busy": busy, "irq": delta(old[0], new[0]), "ticks": {f"{k}/{names[k]}": v for k, v in delta(old[1], new[1]).items()}}
            f.write(json.dumps(row, separators=(",", ":")) + "\n")
            old = new


def self_check():
    head = b"\xff\xd8\xff\xdd\x00\x04\x00\x02\xff\xc0\x00\x0b\x08\x00\x10\x00\x10\x01\x01\x11\x00\xff\xda\x00\x02"
    assert jpeg_fault(head + b"ab\xff\x00\xff\xd0cd\xff\xd9\x00\x00") is None
    assert jpeg_fault(head + b"abcd\xff\xd9") == "0 of 1 restart markers"
    assert jpeg_fault(head + b"ab\xff\xd0c") == "no end"
    assert jpeg_fault(head + b"ab\xff\xd0c\xff\xc4d\xff\xd9") == "marker in the data"
    assert jpeg_fault(b"\x00" * 9) == "no start"


if __name__ == "__main__":
    self_check()
    if sys.argv[1] == "system":
        system(float(sys.argv[2]), sys.argv[3])
    elif sys.argv[1] in ("usb", "csi"):
        camera(sys.argv[1], sys.argv[2], float(sys.argv[3]), sys.argv[4])
