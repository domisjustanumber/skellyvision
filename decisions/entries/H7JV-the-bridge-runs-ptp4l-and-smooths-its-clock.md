# H7JV — The bridge runs ptp4l, and keeps its own device clock that follows the PTP clock

**Status:** accepted, 2026-12-22 (user; the agent proposed it after the tests on the LuckFox Aura). Absorbed into
[`specs/phase1-bridge.md#ptp`](../../specs/phase1-bridge.md#ptp),
[`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml),
[`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-22 (at landing, before the first push; no PR yet).

## Decision

1. The bridge starts the program `ptp4l` of linuxptp when PTP goes on, and stops it when PTP goes off. When
   `ptp4l` stops by itself, the bridge starts it again after 5 s.
2. Only a device with a PTP hardware clock on its interface has the PTP features. The XML of another device
   does not have them. So Windows and a laptop with software timestamps have no PTP features.
3. The features have the names of the SFNC (verify): `PtpEnable`, `PtpDataSetLatch`, `PtpStatus`,
   `PtpServoStatus`, `PtpOffsetFromMaster`, `PtpClockID` and `PtpGrandmasterClockID`. A receiver writes
   `PtpDataSetLatch` before it reads the values.
4. The bridge refuses a change of `PtpEnable` while a source acquires. It refuses `TimestampReset` while PTP
   is on. The config key `ptp` turns PTP on at the start. The default is off.
5. The device clock is a line over the monotonic clock. The bridge reads the PTP clock each second:
   - With no active stream, the device clock steps to the PTP time.
   - With an active stream, a difference of 1 ms or less goes away gradually, with a rate of 100 ppm or less.
   - With an active stream, a larger difference waits until no stream is active.
6. `PtpServoStatus` is Locked when the port is the master or follows one, and the device clock is not more
   than 5 µs from the PTP clock.

## Reason

- ptp4l is the PTP program of Buildroot, and it has the election and the servo. PTP in the bridge itself
  would be much more code.
- ptp4l can step the PTP clock. With its own line, the bridge makes the rule for a stream, and not ptp4l.

## Evidence

One run on the Aura with two CSI cameras. The commands came from `decisions/scripts/H7JV-ptp-features.py`.

- With no other PTP clock, the Aura was the master and Locked 8 s after `PtpEnable`.
- The bridge refused `PtpEnable` off during a stream (status 0x8006).
- ptp4l was killed during a stream of 45 s. The bridge started it again, and it was the master and Locked
  12 s after the loss. No frame was lost. The largest step of the latch fit was 2.4 µs, as with no PTP.
- ptp4l stopped when the bridge stopped.
- Two runs with the laptop as a better master with software timestamps. Its time was years from the time of
  the Aura. Each run had a stream of 40 s in which the master appeared, and a stream of 125 s in which the
  master went away and came back. The first run had a `step_threshold` of 20 µs and an average for the rate.
  The second run had the code of this entry: 1 ms, and the median slope of the last 10 reads.

| Value | First run | Second run |
|---|---|---|
| Rate of the clock in the stream of 40 s, ppm | 22.71 to 22.84 | 21.33 to 21.58 |
| Largest movement against the laptop in the stream of 125 s, µs | 250 | 200 |
| Largest step of the latch fit in that stream, µs | 337.9 | 54.6 |
| Lost frames | 0 | 0 |

- The offsets that ptp4l measured with no stream changed by up to 134 µs from one second to the next. So the
  movement comes from the software timestamps of the laptop. The state changed between Locked and Unknown
  many times, because the difference was often more than 5 µs.

## Consequences

- A PC with software timestamps is a worse master than an Aura. Do not use it as the master. The timestamp
  latch does not need it.
- The accuracy between two Auras is not measured. It needs a second Aura.

## Open work

See [open-work.md](../open-work.md).
