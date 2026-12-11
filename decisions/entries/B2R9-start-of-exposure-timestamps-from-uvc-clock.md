# B2R9 — Start-of-exposure timestamps, recovered in userspace from the UVC clock of each camera

**Status:** accepted, 2026-12-10 (user, Phase 1 review round one, Q6 and Q7). Absorbed into [`specs/phase1-bridge.md#what-the-timestamp-means`](../../specs/phase1-bridge.md#what-the-timestamp-means), [`specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc`](../../specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc), [`specs/phase1-bridge.md#led-test-tool-in-phase-1`](../../specs/phase1-bridge.md#led-test-tool-in-phase-1), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The GVSP leader timestamp and `ChunkTimestamp` give the start of exposure of the frame.
   `ChunkExposureTime` gives the exposure. The receiver calculates mid-exposure as start plus half of
   the exposure.
2. The device clock is `CLOCK_MONOTONIC` of the bridge, in nanoseconds.
   `GevTimestampTickFrequency` is 1,000,000,000.
3. The bridge reads the UVC metadata node (`V4L2_META_FMT_UVC`) of each camera. It fits the device
   clock to host monotonic time over a rolling window with the SCR, the USB frame number and the host
   time. It converts the PTS of each frame to host monotonic time.
4. When the PTS or the SCR is missing, zero, not monotonic or at an implausible rate, the bridge uses
   the first-packet host time minus a latency for each camera model.
5. A fixed offset for each camera model corrects a PTS that does not mark the true start of exposure.
   The LED test tool measures that offset. The LED test tool is part of Phase 1.
6. Manual exposure is the default (`ExposureAuto` Off). `ExposureTime` in microseconds goes to the V4L2
   control `exposure_time_absolute`, which has steps of 100 µs. Auto exposure stays available, and its
   frames give the last commanded exposure and a flag.

## Reason

- Start of exposure plus the exposure time is the usual convention of camera vendors.
- The default V4L2 timestamp of uvcvideo is the host time of the first USB packet of the frame. That
  is after exposure, readout, JPEG encode and USB transfer, also when the driver marks it as start of
  exposure (spec section 6, verify).
- The clock recovery in userspace is the method of the `hw_timestamps` option of uvcvideo. In
  userspace the bridge can handle the quirks of cheap bridge chips.
- Manual exposure gives a known exposure for each frame, so mid-exposure is known.

## Alternatives rejected

- **A mid-exposure timestamp in the leader.** It breaks the vendor convention.
- **The default kernel timestamp.** It is late by an amount that changes with the camera and the mode.
- **The `hw_timestamps` option of uvcvideo.** It does the same fit in the kernel, with no place to
  handle a bad device.
