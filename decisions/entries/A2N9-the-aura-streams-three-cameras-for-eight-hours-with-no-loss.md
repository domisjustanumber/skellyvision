# A2N9 — The Aura streams three cameras for eight hours with no lost image

**Status:** evidence, 2026-12-30 (measurement of an agent).

## Measurement

Two CSI cameras and a USB camera of an Aura streamed to a computer for eight hours at 278 Mbit/s. All 7,777,264 images
arrived. No packet was missing, and the bridge did not start again.

One LuckFox Aura, image `0.1.0+g8f78fe8` (bridge of commit 4ea77e5), 2026-12-29 and 2026-12-30, a direct 1 Gbit/s cable
to a Windows computer, packets of 1500 bytes, viva-genicam 0.13.1. The script `scripts/A2N9-stream-night.py` ran on the
computer, one run of 28,800 s. The USB camera had an exposure of 8 ms and the full gain, so its JPEG images were large.

| Channel | Camera | Images | Lost before the network | Missing block IDs | Missing packets | Bitrate |
|---|---|---|---|---|---|---|
| 0, H.264 | OV9281 on `CSI0`, 1280x800, 120 fps | 3,452,722 | 0 | 0 | 0 | 25 Mbit/s |
| 1, H.264 | IMX219 on `CSI1`, 1920x1080, 30 fps | 864,215 | 0 | 0 | 0 | 148 Mbit/s |
| 2, JPEG | DECXIN OV9281 on USB, 1280x800, 120 fps | 3,460,327 | 0 | 0 | 0 | 105 Mbit/s |

No channel had a pause of 1 s, and the receiver asked for no packet again.

The state of the board, one sample each minute:

- The SoC had a mean of 61.3 °C and a maximum of 63.2 °C.
- The bridge used 13.4 MB of memory at the start and 13.9 MB after 7 minutes. It went to 30.4 MB in one step at
  approximately 30 minutes. In the next 7.5 hours it went up to 32.0 MB, in steps of 264 kB.
- The free memory stayed at approximately 850 MB.

The mean load of the computer was 6 %, and the highest sample was 36 %.

## Limits

- One run on one board. The computer had almost no other work.
- The cause of the step in the memory is not known. The slow increase of approximately 0.2 MB in each hour did not stop
  in this run, so the test does not show that the memory has a limit.
- The script finds a loss from the block IDs and the time stamps. It did not decode the images.
- The bridge did not have the split of the throughput limit by need.
