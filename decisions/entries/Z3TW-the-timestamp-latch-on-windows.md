# Z3TW — The timestamp latch on Windows has steps of 1 to 6 µs

**Status:** evidence, 2026-12-23 (the Windows part of step 3 of the plan of [ADR-ZQB8](ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md)).

## Decision

This entry holds measurements. It decides nothing.

## Evidence

### Setup

- A Windows 11 desktop had a direct 1 Gbit/s cable to the LuckFox Aura. Its network chip was an Intel
  I226-V with driver 2.1.5.7. The Aura had the receive delay of [ADR-XH7J](XH7J-receive-delay-of-the-aura-ethernet-driver.md), and PTP was off.
- The receiver was `gige-bridge rx --sync-log` of commit `d4fcc2c`, built for `x86_64-pc-windows-gnu`.
- `decisions/scripts/QN83-latch-steadiness.py` made the numbers. The words "step" and "ahead" are those of
  [ADR-QN83](QN83-how-steady-the-timestamp-latch-is.md).
- Another agent session made the runs on the desktop and sent the summary. The sample files stay there.

### Results

Two runs of 70 s for each condition. All values are in µs.

| Condition | Round trip, min | Round trip, median | Step, rms | Step, max | Ahead, rms | Ahead, max |
|---|---|---|---|---|---|---|
| No stream, run 1 | 100 | 156 | 6.0 | 24.6 | 15.3 | 27.4 |
| No stream, run 2 | 104 | 153 | 2.1 | 6.2 | 12.2 | 24.2 |
| Two CSI cameras, run 1 | 99 | 136 | 1.4 | 4.6 | 3.8 | 10.5 |
| Two CSI cameras, run 2 | 94 | 141 | 1.0 | 4.2 | 3.4 | 9.5 |

- No frame was lost and no frame was sent again. Each camera gave 119.8 fps.
- The rates of the two clocks differed by 1.2 to 3.0 ppm.
- The desktop did other work: its CPU load was 5.5 to 13.1 %.
- A trial of 5 s at a CPU load of approximately 43 % lost 4 blocks on one stream.
- The streams needed a temporary inbound rule in Windows Firewall. Without it, `rx` stopped with "no test
  packet arrived".

## Consequences

- The lowest round trip on Linux with the same receive delay was 90 to 96 µs ([ADR-XH7J](XH7J-receive-delay-of-the-aura-ethernet-driver.md)). Windows gives almost the same.
- The runs of ADR-QN83 on Linux had the old receive delay. So the steps of the two systems cannot be compared.
- The constant error on Windows is not measured. The round trip limits it to half of its value:
  approximately 50 µs.
- The latch is less steady with no stream, as on Linux. The cause is not known.

## Open work

See [open-work.md](../open-work.md).
