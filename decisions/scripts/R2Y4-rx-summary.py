"""Summarise a run of `gige-bridge rx` and the log of its bridge.

Usage: python3 <this file> <rx.jsonl or board log> [<file> ...]

A file with JSON lines is the output of `gige-bridge rx`. The totals come from its summary line.
"No frames" is the time of the run less the time that the frames cover. "After start" leaves out
the first 5 lines of each stream and each line with fewer than 90% of the median frames, because a
camera starts or is absent in them.

Any other file is a bridge log. It can also hold one line each minute in this form, with the user
and system CPU ticks of the bridge (100 each second), its RSS in kB and the SoC temperature in
0.001 degC: `min <n> ticks <user> <system> rss=<kB> temp=<m degC>`.
"""

import json
import re
import statistics
import sys
from datetime import datetime

TICKS_PER_MINUTE = 100 * 60
SKIP = 5


def receiver(lines):
    rows = [json.loads(line) for line in lines]
    for s in next(r for r in rows if r.get("summary"))["streams"]:
        part = [r for r in rows if r.get("stream") == s["stream"]]
        usual = statistics.median(r["frames"] for r in part)
        steady = [r for r in part[SKIP:] if r["frames"] >= 0.9 * usual]
        jitter = [r["interval_jitter_us"] for r in steady]
        frame_ms = statistics.median(r["mean_interval_ms"] for r in steady)
        silent = s["seconds"] - s["frames"] * frame_ms / 1e3
        fallback, start = [], 0.0
        for r in part:
            if r["ts_fallback"]:
                fallback.append(f"{r['ts_fallback']} at {start:.0f} s")
            start += r["seconds"]
        print(
            f"  stream {s['stream']}: {s['seconds']:.1f} s, frames {s['frames']}, "
            f"{s['fps']:.2f} fps, no frames {silent:.2f} s\n"
            f"    missing {s['missing_blocks']}, incomplete {s['incomplete']}, "
            f"with resend {s['frames_with_resend']}\n"
            f"    fallback {s['ts_fallback']} ({', '.join(fallback)})\n"
            f"    JPEG bytes p50 {s['jpeg_bytes_p50']}, p90 {s['jpeg_bytes_p90']}, "
            f"max {s['jpeg_bytes_max']}; {s['mbit_s']:.1f} Mbit/s\n"
            f"    mid-exposure to arrival, mean {s['exposure_to_arrival_ms']:.2f} ms\n"
            f"    after start: frame interval {frame_ms:.4f} ms, interval sd of one line, "
            f"median {statistics.median(jitter):.2f} us, max {max(jitter):.2f} us"
        )
    sync = [r for r in rows if r.get("sync")]
    full = [r for r in sync if r["samples"] == sync[-1]["samples"]]
    drift = [r["drift_ppm"] for r in full]
    print(
        f"  clock sync, {len(full)} fits of {full[0]['samples']} samples: "
        f"drift {min(drift):.2f} to {max(drift):.2f} ppm, "
        f"largest residual rms {max(r['residual_rms_us'] for r in full):.1f} us"
    )


def board(lines):
    minutes, stats, lost = [], {}, {}
    for line in lines:
        if m := re.match(r"min (\d+) ticks (\d+) (\d+) rss=(\d+) temp=(\d+)", line):
            minutes.append([int(x) for x in m.groups()])
        elif '"stats"' in line:
            r = json.loads(line[line.index("{") :])
            stats[r["stats"]] = r["values"]
        elif m := re.match(r"\[(\S+)Z .*source (\d+): camera (lost|.* is back)", line):
            at = datetime.fromisoformat(m[1])
            if m[3] == "lost":
                lost[m[2]] = at
            else:
                print(f"  source {m[2]}: back after {(at - lost.pop(m[2])).total_seconds():.2f} s")
    if minutes:
        first, last = minutes[0], minutes[-1]
        cpu = (last[1] + last[2] - first[1] - first[2]) / TICKS_PER_MINUTE / (last[0] - first[0])
        rss = [m[3] for m in minutes]
        temp = [m[4] / 1e3 for m in minutes]
        print(
            f"  {last[0] - first[0]} min: CPU {cpu:.1%} of one core, RSS {min(rss)} to {max(rss)} kB, "
            f"SoC {min(temp):.1f} to {max(temp):.1f} degC"
        )
    for n, v in sorted(stats.items()):
        print(
            f"  source {n}, last bridge statistics: captured {v['frames_captured']}, "
            f"dropped {v['frames_dropped']}, packets resent {v['packets_resent']}, "
            f"latency mean {v['latency_mean_us'] / 1e3:.2f} ms, max {v['latency_max_us'] / 1e3:.2f} ms"
        )


for name in sys.argv[1:]:
    with open(name) as f:
        text = f.read().splitlines()
    print(name)
    (receiver if text[0].startswith("{") else board)(text)
