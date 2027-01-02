"""Calculate the longest queue of a switch at the port of a receiver, when all Auras start their images at the same moment.

    python F37E-switch-queue.py

Each Aura has four streams and a port of 1 Gbit/s. The receiver gives the Auras 90 % of its port in equal parts.
"""
SIZE = 1538  # bytes of a packet on the wire


def queue(auras, link, limit, group, streams=4, seconds=0.006):
    gap = group * SIZE / (limit / streams / 8)
    t, ends = 0, []
    for start in sorted(k * gap for k in range(int(seconds / gap) + 1) for _ in range(streams)):
        t = max(t, start)
        for _ in range(group):
            t += SIZE * 8 / 1e9
            ends.append(t)
    now = last = most = 0
    for t in ends:
        now = max(0, now - (t - last) * link / 8) + SIZE * auras
        last, most = t, max(most, now)
    return most / 1000


print("receiver  Auras  limit of each  groups of 8  groups of this rule")
for link, counts in ((1e9, (2, 5, 10)), (2.5e9, (3, 5, 10)), (10e9, (5, 10, 11, 20, 40))):
    for auras in counts:
        limit = min(950e6, 0.9 * link / auras)
        group = max(1, int(min(12000, limit * 12 / 1e6)) // 1472)
        print(f"{link / 1e9:>5} G {auras:>7} {limit / 1e6:>10.0f} Mbit/s {queue(auras, link, limit, 8):>7.0f} kB"
              f" {queue(auras, link, limit, group):>9.0f} kB, groups of {group}")
