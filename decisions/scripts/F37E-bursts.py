"""Count the packets of each burst in a file of `HCZ9-pace-tap.py`. Runs on the Aura or on a computer.

    python3 F37E-bursts.py FILE

The network chip splits a group of packets, so the recorder sees a group as one long packet.
"""
import collections, struct, sys
sizes, packets = collections.Counter(), []
for at, _, length, _ in struct.iter_unpack("<QHH20s", open(sys.argv[1], "rb").read()):
    sizes[-(-length // 1472)] += 1; packets.append((at, length))
print("packets in one burst:", dict(sorted(sizes.items())), "| packets", sum(k * v for k, v in sizes.items()))
first = total = most = 0
for at, length in packets:
    total += length
    while at - packets[first][0] > 1_000_000:
        total -= packets[first][1]; first += 1
    most = max(most, total)
print(f"most bytes in 1 ms: {most / 1000:.0f} kB = {most * 8 / 1000:.0f} Mbit/s")
