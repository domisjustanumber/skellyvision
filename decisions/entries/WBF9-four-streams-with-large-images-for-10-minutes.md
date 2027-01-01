# WBF9 — The Aura sends two CSI cameras and two streams of 150 kB images for 10 minutes with no loss

**Status:** evidence, 2027-01-01 (measurement of an agent).

## Measurement

One LuckFox Aura, image `0.1.0+g0105239`, kernel pacing (fq), 1 Gbit/s through a switch to a Windows 11 computer, packets
of 1500 bytes, viva-genicam 0.13.1 (release `wheels-v0.13.1-jpeg.3`). One run of 600 s, after one run of 60 s that also
lost nothing. The first 10-minute runs had images of 25 to 59 kB ([ADR-R2Y4](R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)).

| Stream | Images | Rate | Lost |
|---|---|---|---|
| OV9281 on `CSI0`, 1280x800, 120 fps, H.264 | 71,964 | 9 Mbit/s | 0 |
| IMX219 on `CSI1`, 1920x1080, 30 fps, H.264 | 18,012 | 147 Mbit/s | 0 |
| JPEG files of 151 kB in the mean, 1280x720, 120 fps | 72,043 | 148 Mbit/s | 0 |
| JPEG files of 145 kB in the mean, 1280x720, 120 fps | 72,042 | 139 Mbit/s | 0 |

- All streams together: 234,061 images and approximately 443 Mbit/s.
- No packet was missing and none was sent again. There was no long step of a time stamp, and no Ethernet pause frame.
- The bridge dropped and skipped 0 images. Its highest latency was 16.9, 40.9, 11.3 and 10.4 ms.
- The SoC was at 55 °C at the end. The mean load of the computer was 6 %.

`scripts/WBF9-large-images.sh` makes the images with ffmpeg 9.0.2, changes the config and starts
`scripts/WBF9-four-streams.py`, which counts the losses.

## Limits

- The two JPEG streams came from files on the board (`replay`), not from USB cameras. Thus the run does not test the USB
  bus, the USB driver or the capture of large images.
- One board and one long run.
- The tracked shell script takes the address and the key as arguments, and makes the images itself. In this state it did not
  run: the board was switched off after the measurement.

## Open work

See [open-work.md](../open-work.md).
