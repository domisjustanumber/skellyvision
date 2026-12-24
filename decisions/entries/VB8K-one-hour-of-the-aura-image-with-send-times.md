# VB8K — The Aura image streams two CSI cameras for one hour with kernel pacing and no lost frame

**Status:** evidence, 2026-12-22 (user, one-hour run and load measurement).

## Decision

This entry holds measurements. It decides nothing.

## Evidence

### Setup

- The LuckFox Aura had the image of commit `437daa2`, installed with RAUC
  ([ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md)). After a restart, the bridge started and
  both cameras streamed with no manual step
  ([ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md)).
- Two OV9281 cameras were on the CSI ports: 1280x800 at 120 fps, 2000 µs exposure.
- The bridge gave each packet a send time, and fq sent it
  ([ADR-CSJ1](CSJ1-a-send-time-for-each-packet-with-fq.md)). fq had `flow_limit 10000`. The packet size
  was 1500 bytes.
- A laptop on a direct Ethernet cable ran `gige-bridge rx --seconds 3600`. There was one run.

### Frames

The numbers come from `decisions/scripts/R2Y4-rx-summary.py`.

| | `CSI0` | `CSI1` |
|---|---|---|
| Frames received | 431,562 | 431,560 |
| Mean rate | 119.88 fps | 119.88 fps |
| Missing, incomplete or sent again | 0 | 0 |
| Timestamp fallbacks | 0 | 0 |
| Frame size, median and maximum | 82 kB, 100 kB | 109 kB, 151 kB |
| Bit rate | 81.3 Mbit/s | 112.4 Mbit/s |
| Mid-exposure to arrival, mean | 18.4 ms | 20.7 ms |
| Interval jitter of one second, median and maximum | 16.5 µs, 37.5 µs | 6.4 µs, 30.1 µs |

The clock fit had a drift of 21.8 ppm to 24.0 ppm and a residual of 10.6 µs rms or less. fq sent
62.8 million packets and dropped none. Its mean delay after the send time was 11.9 µs at the end.

### Load of the board

A shell loop read `/proc` and `/sys` every 30 s. `decisions/scripts/C10Z-board-load.py` gave the numbers.

| | Mean | Maximum |
|---|---|---|
| CPU of the bridge, of one core | 84.6 % | 104.2 % |
| CPU of the board, of all four cores | 24.3 % | 29.7 % |
| RAM in use on the board, of 986 MB | | 96 MB |

- The CPU of the bridge followed the bit rate: 74 % at 168 Mbit/s and 100 % at 230 Mbit/s, each a mean
  of 5 minutes. The run of [ADR-C10Z](C10Z-one-hour-of-two-csi-cameras-on-the-aura.md) had 98 Mbit/s and
  54 %.
- The memory of the bridge was 8,556 kB for 30 minutes. It then increased to 9,344 kB as the frames
  became larger.
- The SoC was at 46.9 °C at the start, 55.9 °C at its maximum and 55.1 °C at the end.

### CPU use of the two pacing methods

`decisions/scripts/VB8K-pacing-cpu.sh` ran each method for 20 s at approximately 239 Mbit/s, and measured
the CPU for 12 s. The first run used the same commands before they were in the script. It had the opposite
sequence, and `flow_limit 100`.

| Pacing | CPU of one core, first run | Second run | Missing frames |
|---|---|---|---|
| fq, send times | 103.5 % | 103.0 % | 0 |
| Userspace | 120.5 % | 121.4 % | 0 |

The first run with fq had frames of up to 153 kB, more than 100 packets, and `flow_limit 100`. No frame
was missing in its 20 s.

### Limits

- The board was open on a table, with no case. The room temperature was not measured.
- The temperature still increased a small quantity at the end: its mean was 0.3 °C higher in the sixth
  10 minutes than in the fifth.
- One hour does not show a slow memory leak.
- No LED test was made, so the offset of the timestamps is not known.

## Open work

See [open-work.md](../open-work.md).
