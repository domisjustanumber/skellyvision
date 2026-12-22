#!/usr/bin/env python3
"""Compares the timestamp latch with PTP, for one run with the two methods at the same time.

Usage: latch-against-ptp.py FOLDER

The folder holds these files. All times are in ns.
  latch.csv   t0, t1, device: from `gige-bridge rx --sync-log` on the laptop
  laptop.log  ptp4l on the laptop, with free_running=1: CLOCK_REALTIME against the PTP clock
  host.csv    monotonic, realtime, gap: the two clocks of the laptop
  phc.csv     monotonic, PTP clock, gap: the two clocks of the Aura

For each method, it finds the monotonic clock of the laptop minus the monotonic clock of the Aura.
"""

import bisect
import csv
import re
import statistics as st
import sys
from pathlib import Path


def rows(path, header=False):
    with open(path, newline="") as f:
        return [tuple(int(v) for v in r) for r in list(csv.reader(f))[header:]]


def between(points, x):
    """Linear interpolation in a sorted list of (x, y)."""
    k = min(max(bisect.bisect(points, (x,)), 1), len(points) - 1)
    (x0, y0), (x1, y1) = points[k - 1], points[k]
    return y0 + (y1 - y0) * (x - x0) / (x1 - x0)


def main():
    d = Path(sys.argv[1])
    latch = rows(d / "latch.csv", header=True)
    host = [(m, r - m) for m, r, _ in rows(d / "host.csv")]
    phc = [(m, p - m) for m, p, _ in rows(d / "phc.csv")]
    line = re.compile(r"ptp4l\[([\d.]+)\]: master offset\s+(-?\d+) .* path delay\s+(-?\d+)")
    ptp = [(int(float(a) * 1e9), int(b), int(c)) for a, b, c in line.findall((d / "laptop.log").read_text())]

    # The laptop minus the Aura from the latch: the quarter with the lowest round trip.
    low = sorted(latch, key=lambda s: s[1] - s[0])[: len(latch) // 4]
    pts = sorted(((t0 + t1) // 2, (t0 + t1) // 2 - dev, t0 - dev, t1 - dev) for t0, t1, dev in low)
    x0, y0 = pts[0][0], pts[0][1]
    mx = st.fmean(p[0] - x0 for p in pts)
    my = st.fmean(p[1] - y0 for p in pts)
    b = sum((p[0] - x0 - mx) * (p[1] - y0 - my) for p in pts) / sum((p[0] - x0 - mx) ** 2 for p in pts)

    diff, delays = [], []
    for t, offset, delay in ptp:
        if not (latch[0][0] <= t <= latch[-1][1] and host[0][0] <= t <= host[-1][0]):
            continue
        guess = y0 + my + b * (t - x0 - mx)
        by_ptp = offset - between(host, t) + between(phc, t - guess)
        # ptp4l adds the 37 s between TAI and UTC. Remove whole seconds.
        error = guess - by_ptp
        diff.append((error - round(error / 1e9) * 1e9) / 1e3)
        delays.append(delay / 1e3)
    diff_sorted = sorted(diff)
    print(f"{len(diff)} PTP values over {(latch[-1][1] - latch[0][0]) / 1e9:.0f} s, {len(low)} latch samples")
    print(
        f"latch minus PTP us: median {st.median(diff):.1f}, min {diff_sorted[0]:.1f}, "
        f"max {diff_sorted[-1]:.1f}, standard deviation {st.pstdev(diff):.1f}"
    )
    print(f"PTP path delay us: median {st.median(delays):.1f}, min {min(delays):.1f}, max {max(delays):.1f}")
    rtt = [(t1 - t0) / 1e3 for t0, t1, _ in low]
    m, r = st.median(diff), st.median(rtt)
    print(f"latch round trip of these samples us: median {r:.0f}")
    print(f"if PTP is right: outward trip {r / 2 - m:.0f} us, return trip {r / 2 + m:.0f} us")


if __name__ == "__main__":
    main()
