# QG77 — Host clock sync by GigE Vision timestamp latch ping-pong, with no PTP in Phase 1

**Status:** accepted, 2026-12-10 (user, Phase 1 review round one, Q8). Absorbed into [`specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock`](../../specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock), [`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The receiver maps the bridge clock to its host clock with the standard GigE Vision timestamp latch.
   It records host time t0, writes the latch bit, and records host time t1 at the acknowledge. Then it
   reads the latched value.
2. The receiver pairs the device value with the midpoint of t0 and t1. It keeps the samples with the
   lowest round trip in each window, and it fits offset and drift by linear regression. It repeats
   this every few seconds.
3. The bridge latches its clock at the kernel receive timestamp of the WRITEREG packet
   (`SO_TIMESTAMPNS`), not at the time that userspace handles the packet.
4. The bridge publishes `TimestampLatch`, `TimestampLatchValue` and `TimestampReset`, and also the older
   names `GevTimestampControlLatch` and `GevTimestampValue`.
5. Phase 1 has no IEEE 1588 features. PTP stays an option for later, because the GMAC of the Aura has
   hardware timestamps.

## Reason

- The latch needs no PTP master and no daemon on either machine.
- The expected accuracy is tens of microseconds with software timestamps. This is an estimate, and it
  is well inside the error of the UVC timing.
- The kernel receive timestamp removes the scheduling jitter of the bridge from its side of the sample.

## Alternatives rejected

- **A PTP master on the host (ptp4l).** It adds a daemon and a setup step, and Phase 1 does not need
  its accuracy.
- **chrony with hardware timestamps.** It needs NIC support on both machines. It stays an option for
  later.
