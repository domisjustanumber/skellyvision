"""Summarise the timing.csv files that `gige-bridge record --out <folder>` writes.

Usage: python3 <this file> <timing.csv> [<timing.csv> ...]

The interval figures leave out the first 30 frames, because the clock model starts in them.
"""

import csv
import statistics
import sys

SKIP = 30

for name in sys.argv[1:]:
    with open(name, newline="") as f:
        rows = list(csv.DictReader(f))
    fallback = sum(r["source"] == "Fallback" for r in rows)
    late = sum(r["source"] == "Fallback" for r in rows[SKIP:])
    t = [int(r["timestamp_ns"]) for r in rows[SKIP:]]
    d = [(b - a) / 1e6 for a, b in zip(t, t[1:])]
    print(
        f"{name}: frames {len(rows)}, fallback {fallback} ({late} after frame {SKIP}), "
        f"interval sd {statistics.pstdev(d):.4f} ms, min {min(d):.3f} ms, max {max(d):.3f} ms"
    )
