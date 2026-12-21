# R2Y4 — First 10-minute runs and hot-plug on the LuckFox Aura: no frame lost

**Status:** evidence, 2026-12-21 (acceptance runs of the bridge on a LuckFox Aura).

## Decision

This entry records measurements. It changes no rule.

- The bridge on the Aura sent 2 streams of 1280x720 at 120 fps for 10 minutes. No frame was lost.
- It sent 1 stream of 1920x1080 at 120 fps for 10 minutes, with the camera at USB 2.0 speed and
  again at USB 3.0 speed. No frame was lost in the two runs.
- A camera that was unplugged and connected again 3 times streamed again by itself each time. The
  other stream lost no frame.

These runs agree with acceptance tests 1, 2, 7 and 8 of the
[Phase 1 spec](../../specs/phase1-bridge.md#11-development-setup-and-acceptance-tests), within the
limits below.

### Limits

- The JPEG frames were small: the median was 25 to 59 kB. The scenes were dim or simple. The largest
  total was 56 Mbit/s in the 10-minute runs and 67 Mbit/s in the hot-plug run. The runs do not show
  that the bridge works at a high bandwidth.
- There is one run for each case, so there is no spread between runs.
- There was no LED test. The interval shows how regular the timestamps are. It does not show their
  error against the true start of exposure.
- The board had the stock image. The custom image and kernel pacing were not tested.

## Evidence

Hardware: LuckFox Aura (RV1126B), stock LuckFox Buildroot image, kernel 6.1.141. The kernel has no
traffic control, so the bridge paced in userspace. The receiver was a Linux laptop. The packets were
1500 bytes.

Program: `gige-bridge` 0.1.0 with the code of [ADR-ND1X](ND1X-linux-camera-control-and-frame-times.md),
target aarch64 with glibc 2.31. The board ran `gige-bridge run -c <config>`. The laptop ran
`gige-bridge rx`. A shell loop on the board read the CPU ticks, the RSS and the temperature each
minute.

Cameras: the DECXIN OV9281 on a USB 2.0 port (exposure 4000 µs, gain 16), and the ELP AR0234 on the
Type-C port (exposure 6000 µs, gain 190).

The script [`R2Y4-rx-summary.py`](../scripts/R2Y4-rx-summary.py) made the numbers from the output of
`rx` and from the log of the bridge. The raw files are not in git.

| Value | 720p, OV9281 | 720p, ELP | 1080p, ELP, USB 2.0 | 1080p, ELP, USB 3.0 |
|---|---|---|---|---|
| Link speed of the camera (Mbit/s) | 480 | 480 | 480 | 5000 |
| Time (s) | 600.0 | 600.0 | 600.0 | 600.0 |
| Frames | 72,066 | 71,917 | 71,616 | 71,615 |
| Mean rate (fps) | 120.11 | 119.85 | 119.35 | 119.35 |
| Missing, incomplete and re-sent frames | 0 | 0 | 0 | 0 |
| Fallback timestamps, all at the start | 19 | 19 | 19 | 19 |
| Time with no frames (s) | 0.21 | 1.55 | 1.55 | 1.54 |
| Frame interval (ms) | 8.3231 | 8.3220 | 8.3570 | 8.3570 |
| Standard deviation of the interval in 1 s, median and maximum (µs) | 1.31, 2.45 | 1.16, 2.27 | 1.39, 2.49 | 1.03, 2.67 |
| JPEG size, median and maximum (bytes) | 25,464, 26,400 | 28,696, 29,352 | 58,532, 60,620 | 57,992, 59,024 |
| Stream bit rate (Mbit/s) | 24.4 | 27.4 | 55.9 | 54.7 |
| Mean time from mid-exposure to arrival (ms) | 14.79 | 13.49 | 14.07 | 13.29 |
| Bridge latency, mean and maximum (ms) | 6.11, 9.40 | 6.16, 9.37 | 6.27, 8.81 | 6.25, 8.53 |

The two 720p columns are one run. The ELP needs approximately 1.5 s to its first frame. This lowers
its mean rate.

| Value for the bridge | 2 x 720p | 1080p, USB 2.0 | 1080p, USB 3.0 |
|---|---|---|---|
| CPU, percent of one core | 23.7 | 19.0 | 19.2 |
| Largest RSS (kB) | 33,684 | 36,808 | 36,776 |
| SoC temperature (°C) | 43.8 to 49.4 | 47.0 to 48.5 | 43.7 to 45.7 |
| Clock drift from the timestamp latch, fits of 120 samples (ppm) | 22.70 to 24.65 | 22.11 to 24.60 | 21.86 to 23.64 |
| Largest RMS residual of these fits (µs) | 13.4 | 6.7 | 9.3 |

The last statistics line of each bridge log, before the end of the run, had 0 dropped frames.

Hot-plug: the two cameras streamed 1280x720 at 120 fps for 516.8 s. The ELP was at 5000 Mbit/s. A
person unplugged the ELP and connected it to the same port again, 3 times.

- The bridge log gives 5.03 s, 12.04 s and 6.03 s from "camera lost" to "is back".
- The ELP stream used the fallback timestamp for 19 to 20 frames after each start, 77 in total.
- The OV9281 stream had 62,071 frames. 0 were missing, incomplete or re-sent.
- The ELP stream had 58,586 frames, and the receiver also counted 0 missing. The block IDs continue
  after a new open. Thus the receiver does not count the frames of the time without a camera.

## Open work

See [open-work.md](../open-work.md).
