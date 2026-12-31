# T0YK — The Aura streams three cameras at 490 Mbit/s with no loss, and one sender thread sets the limit

**Status:** evidence, 2026-12-29 (measurement of an agent).

## Measurement

With the settings that the bridge allows, three cameras send up to 426 Mbit/s with no lost image. Above that range, the
Aura has no loss at 492 Mbit/s and loses images from 539 Mbit/s. The Aura is the end that loses them, not the computer that
receives the streams.

One LuckFox Aura, image `0.1.0+g8f78fe8` (bridge of commit 4ea77e5), 2026-12-29, a direct 1 Gbit/s cable to a Windows
computer, packets of 1500 bytes, viva-genicam 0.13.1. An OV9281 on `CSI0` had 1280x800 and 120 fps, an IMX219 on `CSI1`
had 1920x1080 and 30 fps, and a DECXIN OV9281 on USB had 1280x800 and 120 fps (JPEG, 98 Mbit/s).
`scripts/T0YK-raise-the-rate.py` gave both H.264 encoders the same limit and the QP range 1 to 51, and raised the limit.

The installed bridge, one run of 60 s for each limit and three runs for the last:

| Limit of each encoder | All streams | Lost images |
|---|---|---|
| 30, 100, 150 Mbit/s | 150, 260, 347 Mbit/s | 0 |
| 200 Mbit/s, the highest that the bridge takes | 425 to 426 Mbit/s | 0, 0, 0 |

For higher rates, a test program had `MAX_ENCODER_BITRATE_BPS` at 800 Mbit/s. The throughput limit was off, and the CSI
cameras had the full gain. Two runs of 20 s for each limit. "Skipped" is an image that the camera of `CSI0` gave and the
bridge did not take. "Dropped" is an image that the send queue dropped. "Thread" is the use of one core by the sender thread
of `CSI0`.

| Limit | All streams | `CSI0` | Skipped | Dropped | Thread |
|---|---|---|---|---|---|
| 220 | 437, 441 Mbit/s | 182, 186 Mbit/s | 0, 0 | 0, 0 | 41, 43 % |
| 250 | 484, 492 Mbit/s | 203, 210 Mbit/s | 0, 0 | 0, 0 | 54, 58 % |
| 280 | 542, 539 Mbit/s | 241, 238 Mbit/s | 0, 0 | 45, 42 | 84, 81 % |
| 320 | 583, 583 Mbit/s | 252, 252 Mbit/s | 9, 6 | 104, 65 | 86, 85 % |
| 360 | 637, 638 Mbit/s | 275, 276 Mbit/s | 25, 37 | 53, 65 | 85, 84 % |

The cause of the dropped images:

- The bridge makes one `sendmsg` call for each packet. The sender thread then uses approximately 85 % of a core, and most of
  that time is in the kernel.
- With no other stream, `CSI1` stops at 335 Mbit/s and `CSI0` at 329 Mbit/s, one run of 15 s for each limit. With the other
  streams, one stream stops at approximately 300 Mbit/s. The number of cameras does not change this much, so the limit is in
  one thread.
- No packet was missing in any run. The mean load of the computer was 4 to 12 %.
- `tx-usecs` 100 in place of 1000 made no difference, one run of each. A `wmem_max` of 4 MB in place of 212992 bytes also
  made none, two runs of each.

The highest temperature of the SoC was 66.6 °C.

## Limits

- One board, short runs, and a test program for each rate above 426 Mbit/s.
- For the skipped images, the test does not show if the encoder or the capture is too slow.
  [ADR-VYB4](VYB4-the-encoder-budget-of-the-aura.md) found that the encoder gets slower with images of this size.
- Packets of 9000 bytes were not tested, because the computer had an MTU of 1500. One system call for many packets was not
  tested.
