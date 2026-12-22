"""Summarise the load of the bridge and of the board during a run.

Usage: python3 <this file> <bridge log> <system log>

A shell loop on the board wrote one line to each log every 30 s, from `/proc` and `/sys`:

- bridge log: `<uptime s> <thermal_zone0 temp> <utime> <stime> <VmRSS kB>`;
- system log: `<uptime s> <first 8 counters of the cpu line of /proc/stat> mem <MemTotal kB>
  <MemAvailable kB> t <temp>`.

The CPU ticks are 100 each second. The first line of the bridge log is from its start, so the memory
values leave it out.
"""

import sys


def rows(name):
    with open(name) as f:
        return [line.split() for line in f if line.strip()]


bridge = [[int(x) for x in r] for r in rows(sys.argv[1]) if len(r) == 5]
cpu = [(b[2] + b[3] - a[2] - a[3]) / (b[0] - a[0]) for a, b in zip(bridge, bridge[1:])]
temp = [r[1] / 1e3 for r in bridge]
rss = [r[4] for r in bridge[1:]]
print(
    f"bridge, {bridge[-1][0] - bridge[0][0]} s: CPU of one core mean {sum(cpu) / len(cpu):.1f}%, "
    f"max {max(cpu):.1f}%\n"
    f"  RSS kB: first {rss[0]}, last {rss[-1]}, max {max(rss)}\n"
    f"  RSS kB each 10 minutes: {rss[::20]}\n"
    f"  SoC degC: first {temp[0]:.1f}, last {temp[-1]:.1f}, max {max(temp):.1f}\n"
    f"  SoC degC, mean of each 10 minutes: "
    f"{[round(sum(t) / len(t), 1) for t in (temp[i : i + 20] for i in range(0, len(temp), 20))]}"
)

system = [([int(x) for x in r[1:9]], int(r[10]), int(r[11])) for r in rows(sys.argv[2])]
busy = []
for (a, _, _), (b, _, _) in zip(system, system[1:]):
    d = [y - x for x, y in zip(a, b)]
    busy.append(1 - (d[3] + d[4]) / sum(d))  # idle and iowait
used = [(total - free) / 1024 for _, total, free in system]
print(
    f"board, {len(system)} samples: all cores busy mean {sum(busy) / len(busy):.1%}, "
    f"max {max(busy):.1%}; RAM in use max {max(used):.0f} MB of {system[0][1] / 1024:.0f} MB"
)
