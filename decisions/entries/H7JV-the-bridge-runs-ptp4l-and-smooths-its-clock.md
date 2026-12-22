# H7JV — The bridge runs ptp4l, and keeps its own device clock that follows the PTP clock

**Status:** proposed, 2026-12-22. It gives the details of rules 2 to 7 of
[ADR-ZQB8](ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md). The text for section 6 and section 7 of the
Phase 1 spec goes in when this entry is accepted.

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
- One run with the laptop as a better master with software timestamps, and `step_threshold` 20 µs in place
  of the 1 ms that the code has now. The time of the laptop was years from the time of the Aura.
  The clock of a stream of 40 s stayed (rate 22.71 to 22.84 ppm), and the Aura was Locked 2 s after its end.
  In a stream of 125 s the master went away and came back. The clock did not jump, and no frame was lost.
  But the lock was lost 4 times in 60 s while the master was there, and the device clock moved by up to
  250 µs in the first 20 s. So `step_threshold` is 1 ms, and the rate of the device clock is the
  median slope of the last 10 reads. This is not tested with a master yet.

## Open work

See [open-work.md](../open-work.md).
