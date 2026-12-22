# XH7J — The Aura image sets the receive delay of its Ethernet driver to 33 µs

**Status:** accepted, 2026-12-22 (user). It is not absorbed: no normative document covers the image of the
Aura.

## Decision

1. The start-up script `S46ethernet-latency` sets `rx-usecs 33` with `ethtool` on each interface with a
   name that starts with `eth` or `en`. The start-up continues when this fails.
2. The image has `ethtool` and linuxptp. The two linuxptp start-up scripts of Buildroot do nothing,
   because PTP is off until the user turns it on.

## Reason

- The bridge takes the time of a latch when the kernel receives the packet. The `stmmac` driver of the
  Aura waited before it reported a packet (`rx-usecs 327`). So the outward trip was longer than the
  return trip, and the midpoint was wrong.

## Evidence

The laptop, the cable and the streams are those of [ADR-QN83](QN83-how-steady-the-timestamp-latch-is.md): two
CSI cameras. ptp4l 4.4 ran on the Aura as the master with hardware timestamps, and on the laptop with
software timestamps and `free_running=1`, at the same time as the latch. One run of 70 s for each setting,
with 35 PTP values. `decisions/scripts/XH7J-latch-against-ptp.py` made the numbers. All values are in µs.

| `rx-usecs` | Latch minus PTP, median | Min to max | Standard deviation | Latch round trip, median of the best quarter | PTP path delay, median |
|---|---|---|---|---|---|
| 327 | -83.8 | -130.1 to -53.1 | 10.7 | 302 | 11.4 |
| 33 | 4.3 | -10.6 to 126.4 | 21.5 | 99 | 10.8 |

- PTP on the laptop has software timestamps, so it is not the true time. Its path delay reached 143.5 in
  the second run.
- Three runs of 32 s with no PTP: the lowest round trip was 286 with the old setting, and 92 (two cameras)
  and 96 (no stream) with the new one. No frame was lost.
- The image of commit `3feb8b5` set the value at its start (`ethtool` shows 32), and PTP was off. One run of
  32 s with two cameras: the lowest round trip was 90, and no frame was lost.
- The PTP clock of the Aura and its `CLOCK_MONOTONIC` had the same rate for 12 s, to 0.2 µs.

## Consequences

- The latch agrees with PTP to 4.3 µs in the median of one run. The goal of
  [ADR-ZQB8](ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md) is 50 µs.
- The Aura gets more interrupts for received packets. It receives few packets.
- The setting `rx-usecs 33` is for the Aura. Another bridge computer keeps its own setting.

## Open work

See [open-work.md](../open-work.md).
