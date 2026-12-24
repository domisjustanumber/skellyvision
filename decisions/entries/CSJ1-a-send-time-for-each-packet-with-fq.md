# CSJ1 — The bridge gives fq a send time for each packet, not a socket rate

**Status:** accepted, 2026-12-22 (user; the agent proposed it after the first run of the image with fq on
the LuckFox Aura). Absorbed into [`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), 2026-12-22 (at landing, before the first push; no PR yet).

## Decision

1. With fq, the bridge sets `SO_TXTIME` with `CLOCK_MONOTONIC` on the socket of each stream. It gives
   each packet the send time of its token bucket. fq holds the packet until that time.
2. The bridge does not set `SO_MAX_PACING_RATE`.
3. The rate stays the one of section 8 of the [spec](../../specs/phase1-bridge.md#8-network-and-pacing).
   The token bucket is the same with fq and in userspace. The `GevSCPD` gap is part of the send time.
4. After each frame, the bridge waits for the send time of the last packet. Late frames then stay in the
   queue of the bridge, not in the kernel.
5. When `SO_TXTIME` fails, the bridge gives a warning and paces in userspace.
6. This changes points 2 and 8 of
   [ADR-DY92](DY92-pacing-packet-size-and-throughput-limit.md) and the first list of section 8 of the
   spec. The other points of that entry stay. The bridge still does not use ETF or a hardware offload.

## Reason

- For a UDP socket, `SO_MAX_PACING_RATE` can only lower the rate that fq uses. `sk_setsockopt` sets
  `sk_pacing_rate` to the lower value of the old and the new rate, and no UDP code raises it
  (Linux 6.1.141 of the LuckFox SDK, `net/core/sock.c`). So a stream stays at the rate of its smallest
  frames. The first frames of a camera can be small.
- A new socket would have a new rate, but also a new port. The receiver knows the stream by its port.
- fq uses `skb->tstamp` as the send time. `CLOCK_MONOTONIC` needs no privilege.

## Consequences

- The defect was in the Linux program on each interface with fq, not only on the Aura.
- The bridge makes one `sendmsg` call with a control message for each packet.

## Evidence

- The LuckFox Aura had the image of commit `9410019` and two OV9281 cameras, 1280x800 at 120 fps, 72 kB
  to 81 kB for each frame. A laptop on a direct cable ran `gige-bridge rx`. There was one run for each
  line. `decisions/scripts/R2Y4-rx-summary.py` gave the numbers.

| Pacing | Time | `CSI0` | `CSI1` | Missing frames |
|---|---|---|---|---|
| fq, `SO_MAX_PACING_RATE` | 30 s | 44.9 fps | 24.3 fps | 2,229 and 2,841 |
| fq, `SO_MAX_PACING_RATE`, second run | 10 s | 45.3 fps | 24.5 fps | 728 and 927 |
| Userspace | 10 s | 119.0 fps | 119.0 fps | 0 |
| fq, send times | 20 s | 119.5 fps | 119.5 fps | 0 |

- With send times, fq dropped no packet, and its mean delay after the send time was 12.8 µs.
- `gev::pacing` has tests for a rate that increases and for a datagram with a send time.

## Alternatives rejected

- **Userspace pacing on the Aura.** It also gave no lost frame here. But the kernel wakes at the send
  time of a packet with no thread switch, and section 8 of the spec makes fq the primary mechanism.
- **A higher first rate.** The rate still goes down with the first small frame, and stays there.

## Open work

See [open-work.md](../open-work.md).
