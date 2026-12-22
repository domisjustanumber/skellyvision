# QN83 — The timestamp latch is steady to some microseconds, and its constant error is not known

**Status:** evidence, 2026-12-22 (step 1 of the plan of [ADR-ZQB8](ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md)).

## Decision

This entry holds measurements. It decides nothing.

## Evidence

### Setup

- The LuckFox Aura had the image of commit `344953b`. A direct 1 Gbit/s Ethernet cable went to a Linux
  laptop. The network chip of the laptop has software timestamps only.
- The receiver was `gige-bridge rx` with the option `--sync-log`. It takes 8 samples each 2 s and keeps the
  last 120. The fit uses the quarter with the lowest round trip.
- `decisions/scripts/QN83-latch-steadiness.py` made the numbers. "Step" is the change of the mapped time at a
  new fit. "Ahead" is the best sample of the next burst against the fit.

### Between the laptop and the Aura

Two runs of 70 s for each condition. All values are in µs.

| Condition | Round trip, min | Round trip, median | Step, rms | Step, max | Ahead, rms | Ahead, max |
|---|---|---|---|---|---|---|
| No stream, run 1 | 315 | 450 | 9.0 | 27.1 | 24.2 | 49.9 |
| No stream, run 2 | 293 | 496 | 8.2 | 20.5 | 22.6 | 41.2 |
| Two CSI cameras, run 1 | 281 | 338 | 2.2 | 4.4 | 8.5 | 16.4 |
| Two CSI cameras, run 2 | 283 | 342 | 2.4 | 5.7 | 11.6 | 27.8 |

- The rates of the two clocks differed by 21 to 24 ppm.

### The receiver on the Aura itself

One run of 40 s for each condition. The bridge and the receiver used the same clock, so the true offset
was 0.

- The midpoint of the round trip was 18.4 µs late (17.9 to 18.8 µs), with and without the two streams. The
  outward trip took 8 µs of a round trip of 52 to 54 µs.
- The bridge takes the time when the kernel receives the packet. The receiver takes its second time after
  the bridge made the answer and the receiver read it. So the return trip is longer.

## Consequences

- The step is much smaller than the goal of 50 µs. These runs do not show that the latch meets that goal,
  because a steady sample can have a constant error.
- Between the laptop and the Aura, the constant error is not known. The round trip limits it to half of
  its value: approximately 140 µs for a round trip of 281 µs.
- The constant error is the same for each Aura of the same type on the same PC, if their networks are the
  same. This is an inference. No run had two Auras.

## Open work

See [open-work.md](../open-work.md).
