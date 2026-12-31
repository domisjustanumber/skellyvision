# 0NDG — On Linux, the bridge gives short groups of packets to the kernel in one call

**Status:** accepted, 2026-12-31 (user; the agent proposed it after the user asked for a higher speed limit of the
Aura). Absorbed into [`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), 2026-12-31 (at landing, before the first push; no PR yet).

## Decision

1. On Linux, the data packets of a frame go to the kernel in groups, with one call for each group (`UDP_SEGMENT`). The
   network chip or the kernel makes the packets of it. The packets on the wire stay the same.
2. A group has at most 12000 bytes, which is 8 packets of 1500 bytes. This is 0.1 ms at 1 Gbit/s, the same as the
   burst that the token bucket allows. A packet of 9000 bytes goes alone.
3. A group has one send time, the time of its first packet. The mean rate of a stream stays the one of
   [section 8 of the spec](../../specs/phase1-bridge.md#8-network-and-pacing).
4. The leader and the trailer go alone. With a gap after each packet (`GevSCPD`), each packet goes alone.
5. When the kernel refuses a group, the bridge gives a warning, and each packet of that stream goes alone from then on.
6. Windows and macOS keep one call for each packet.

## Reason

One call for each packet uses approximately 85 % of a core of the Aura at 270 Mbit/s. One thread sends one stream, so
this is the limit of a stream ([ADR-T0YK](T0YK-the-highest-data-rate-of-the-aura.md)).

## Consequences

- The packets of a group follow each other with no space. The switch and the receiver must take bursts of 12 kB from
  each stream. The receiver of the tests lost none.
- This is an offload of the network chip, for the split of a group only. The send times stay in fq.

## Evidence

One LuckFox Aura with the image of `f8fca0c` (kernel 6.1.197), 2026-12-31, 1 Gbit/s through a switch to a Windows computer
with a 2.5 Gbit/s link, packets of 1500 bytes, viva-genicam 0.13.1. "Before" is `f8fca0c`, "after" is the same with
this rule. In both, `MAX_ENCODER_BITRATE_BPS` was 800 Mbit/s. "Thread" is the use of one core by the busiest sender
thread.

[`0NDG-made-up-images.py`](../scripts/0NDG-made-up-images.py) sends random bytes as JPEG images at 120 fps. A first
version of it, with the same load, gave these numbers. One run of 8 s for each line, if the line does not say more:

| Streams | Program | Images, all streams | Dropped by the Aura | Thread |
|---|---|---|---|---|
| 1 | before | 266 Mbit/s of 300 | 116 | 86 % |
| 1 | after | 404 Mbit/s | 0 | 22 % |
| 1 | after | 786 Mbit/s of 800 | 27 | 42 % |
| 3 | before | 663 Mbit/s | 0 | 51 % |
| 3 | before | 768 Mbit/s of 850 | 312 | 61 % |
| 3 | after | 861 Mbit/s | 0 | 16 % |
| 3 | after, 3 runs of 50 s | 852 to 853 Mbit/s | 0, 0 and 3 of approximately 18,000 for each run | 19 % |
| 4 | after | 860 Mbit/s | 0 | 15 % |

No packet was missing in any run. The highest temperature was 55 °C.

[`T0YK-raise-the-rate.py`](../scripts/T0YK-raise-the-rate.py) with the three cameras, 12 s for each line. The scene was dark, so
the cameras did not give more than 385 Mbit/s:

| Program | All streams | `CSI1` | Dropped | Thread |
|---|---|---|---|---|
| before | 382, 382 Mbit/s | 195, 198 Mbit/s | 13, 30 | 85, 85 % |
| after | 377, 385, 383 Mbit/s | 199, 210, 210 Mbit/s | 0, 0, 0 | 11, 12, 12 % |

Not measured: real cameras above 385 Mbit/s with this rule, the bursts on the wire, a receiver with a 1 Gbit/s link
through the switch, and packets of 9000 bytes.

## Alternatives rejected

- **`sendmmsg`.** One call for many packets, each with its own time. The kernel still does its work for each packet, and
  most of the time of the thread is in the kernel. It was not measured.
- **Larger groups.** They use less of the processor, but the bursts are longer. The threads now use 19 % of a core or less.
