# C10Z — Two CSI cameras stream for one hour with no lost frame

**Status:** evidence, 2026-12-21 (user, one-hour run and load measurement).

## Decision

This entry holds measurements. It decides nothing.

## Evidence

### Setup

- The board, the cameras and the drivers were those of
  [ADR-B3K8](B3K8-two-ov9281-over-csi-at-once.md): the stock LuckFox image, with drivers that were
  loaded by hand. The image of [ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md) was
  not on the board.
- The bridge was the build of commit `6ddd4e2` with the feature `rockchip`. Its config was the example
  config of the image: two cameras, 1280x800 at 120 fps, 2000 µs exposure.
- The stock kernel has no `fq`, so the bridge paced the packets itself. The packet size was 1500 bytes.
- A laptop on a direct Ethernet cable ran `gige-bridge rx --seconds 3600`. There was one run.

### Frames

The numbers come from `decisions/scripts/R2Y4-rx-summary.py`.

| | `CSI0` | `CSI1` |
|---|---|---|
| Frames received | 431,561 | 431,560 |
| Mean rate | 119.88 fps | 119.88 fps |
| Missing, incomplete or sent again | 0 | 0 |
| Timestamp fallbacks | 0 | 0 |
| Frame size, median and maximum | 67 kB, 69 kB | 35 kB, 36 kB |
| Bit rate | 64.6 Mbit/s | 32.9 Mbit/s |
| Mid-exposure to arrival, mean | 19.6 ms | 18.4 ms |
| Interval jitter of one second, median and maximum | 17.6 µs, 29.1 µs | 18.1 µs, 29.5 µs |

The clock fit had a drift of 21.7 ppm to 23.8 ppm and a residual of 7.4 µs rms or less.

### Load of the board

A shell loop read `/proc` and `/sys` every 30 s. `decisions/scripts/C10Z-board-load.py` gave the numbers.

| | Mean | Maximum |
|---|---|---|
| CPU of the bridge, of one core | 54.1 % | 54.9 % |
| CPU of the board, of all four cores | 14.6 % | 15.0 % |
| RAM in use on the board, of 986 MB | | 123 MB |

- The memory of the bridge was 6,976 kB. It increased one time, to 7,236 kB, and then stayed there.
- The SoC was at 47.3 °C at the start, 52.6 °C at its maximum and 50.1 °C at the end. The mean of each
  10 minutes was highest in the third one, at 51.7 °C.

### Limits

- The log of the full board started 2 minutes after the bridge.
- The board was open on a table, with no case. The room temperature was not measured.
- One hour does not show a slow memory leak.
- The scenes did not change much, so the frame sizes are not those of motion capture.
- No LED test was made, so the offset of the timestamps is not known.

## Open work

See [open-work.md](../open-work.md).
