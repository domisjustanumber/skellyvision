#!/usr/bin/env python3
"""Shows how steady the timestamp latch is, from the CSV files of `gige-bridge rx --sync-log`.

Usage: latch-steadiness.py [--same-clock] FILE...

It fits the samples as the receiver does: the last 120 samples, the quarter with the lowest round
trip. For each burst of 8 samples it gives two numbers:
  step   the change of the mapped host time at a new fit, against the fit before it
  ahead  the sample of the next burst with the lowest round trip, against the fit
With --same-clock, the receiver and the bridge ran on one computer. The true offset is then 0, and
the script also gives the error of the midpoint.
"""

import csv
import statistics as st
import sys

BURST = 8
WINDOW = 120
WARM_UP_NS = 20e9


def fit(samples):
    keep = sorted(samples, key=lambda s: s[1] - s[0])[: max(2, -(-len(samples) // 4))]
    x0, y0 = keep[0][2], (keep[0][0] + keep[0][1]) / 2
    xs = [s[2] - x0 for s in keep]
    ys = [(s[0] + s[1]) / 2 - y0 for s in keep]
    mx, my = st.fmean(xs), st.fmean(ys)
    var = sum((x - mx) ** 2 for x in xs)
    b = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / var if max(xs) - min(xs) >= 1e9 else 1.0
    return lambda device: y0 + my + b * (device - x0 - mx), b


def pct(values, p):
    v = sorted(values)
    return v[min(len(v) - 1, int(p / 100 * len(v)))]


def main():
    args = sys.argv[1:]
    same = "--same-clock" in args
    for path in (a for a in args if a != "--same-clock"):
        with open(path, newline="") as f:
            s = [tuple(int(v) for v in r) for r in list(csv.reader(f))[1:]]
        rtt = [(t1 - t0) / 1e3 for t0, t1, _ in s]
        steps, ahead, slopes, old = [], [], [], None
        for end in range(BURST, len(s), BURST):
            now, b = fit(s[max(0, end - WINDOW) : end])
            nxt = s[end : end + BURST]
            if s[end][0] - s[0][0] >= WARM_UP_NS and len(nxt) == BURST:
                best = min(nxt, key=lambda x: x[1] - x[0])
                ahead.append(((best[0] + best[1]) / 2 - now(best[2])) / 1e3)
                slopes.append((b - 1) * 1e6)
                if old:
                    steps.append((now(s[end][2]) - old(s[end][2])) / 1e3)
            old = now
        print(f"{path}: {len(s)} samples, {(s[-1][0] - s[0][0]) / 1e9:.0f} s")
        print(
            f"  round trip us: min {min(rtt):.0f}, median {pct(rtt, 50):.0f}, "
            f"p95 {pct(rtt, 95):.0f}, max {max(rtt):.0f}"
        )
        for name, v in (("step", steps), ("ahead", ahead)):
            if v:
                rms = st.fmean([x * x for x in v]) ** 0.5
                print(f"  {name} us: rms {rms:.1f}, max {max(abs(x) for x in v):.1f}, n {len(v)}")
        if slopes:
            print(f"  rate of the clocks ppm: {min(slopes):.2f} to {max(slopes):.2f}")
        if same:
            err = [((t0 + t1) / 2 - d) / 1e3 for t0, t1, d in s]
            best = sorted(range(len(s)), key=lambda i: rtt[i])[: len(s) // 4]
            low = [err[i] for i in best]
            out = [(d - t0) / 1e3 for t0, _, d in s]
            print(
                f"  midpoint error us, quarter with the lowest round trip: median {pct(low, 50):.1f}, "
                f"min {min(low):.1f}, max {max(low):.1f}; outward trip median {pct(out, 50):.1f}"
            )


if __name__ == "__main__":
    main()
