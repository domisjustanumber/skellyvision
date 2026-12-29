# 4NGP — No camera of the Aura loses an image in 16 hours

**Status:** evidence, 2026-12-29 (measurement of an agent).

## Measurement

A USB camera and two CSI cameras gave each image to a program on the board for 16 hours. No image was lost, damaged or
late. The bridge also sent the three cameras to a computer for one hour with no lost image.

One LuckFox Aura, image `0.1.0+gb25711b`, kernel 6.1.141, 2026-12-28 and 2026-12-29. Two OV9281 were on `CSI0` and
`CSI1`, and one DECXIN OV9281 was on a USB 2.0 port. Each camera sent 1280x800. The USB camera had an exposure of 8 ms
and the full gain, so its JPEG images were large.

The script `scripts/4NGP-camera-loss.py` ran on the board with the bridge stopped, one run of each kind:

| Run | Camera | Images | Lost, damaged or late | Rate | Longest step |
|---|---|---|---|---|---|
| 1 h, USB alone | USB | 432,524 | 0 | 120.145 fps | 12.16 ms |
| 1 h, CSI alone | each CSI | 521,114 | 0 | 144.754 fps | 7.08 ms |
| 1 h, all three | each CSI | 521,114 | 0 | 144.754 fps | 7.25 ms |
| 1 h, all three | USB | 432,524 | 0 | 120.145 fps | 12.16 ms |
| 16 h, all three | `CSI0` | 8,337,826 | 0 | 144.754 fps | 6.99 ms |
| 16 h, all three | `CSI1` | 8,337,820 | 0 | 144.754 fps | 7.00 ms |
| 16 h, all three | USB | 6,920,491 | 0 | 120.147 fps | 12.16 ms |

The mean JPEG image of the USB camera had 102 to 113 kB.

The script `scripts/4NGP-stream-receive.py` ran on a Windows computer with a direct 1 Gbit/s cable, one run of 1 hour. It
used viva-genicam at commit 42049ef.

| Channel | Images | Missing block IDs | Missing packets | Mean bitrate |
|---|---|---|---|---|
| 0, CSI, H.264 | 431,655 | 0 | 0 | 24 Mbit/s |
| 1, CSI, H.264 | 431,654 | 0 | 0 | 25 Mbit/s |
| 2, USB, JPEG | 432,587 | 0 | 0 | 111 Mbit/s |

In each run, the SoC stayed below 57 °C, and at least 868 MB of memory was free.

Facts for the code:

- The USB driver hides a damaged image unless its parameter `nodrop` is 1. The script needs `nodrop` at 1.
- The images of the USB camera do not come at equal steps. Approximately 5 % of the steps are 12 ms, and the others are
  8 ms.

## Limits

- In the 16 hours, no network stream ran.
- The CSI cameras gave raw images to the script. The script did not examine their content.
