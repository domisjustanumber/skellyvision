# 5NND — Three cameras of an Aura lose nothing with a shared limit of 250 Mbit/s, and lose images with 200

**Status:** evidence, 2026-12-31 (measurement of an agent).

## Measurement

This is the measurement on an Aura that [ADR-DQG1](DQG1-the-streams-share-the-throughput-limit-by-need.md) did not have.

One LuckFox Aura, image `0.1.0+gf8fca0c`, through a switch to a Windows 11 computer, packets of 1500 bytes, viva-genicam
0.13.1. An OV9281 on `CSI0` (1280x800, 120 fps, H.264), an IMX219 on `CSI1` (1920x1080, 30 fps, H.264) and an OV9281 on USB
(1280x800, 120 fps, JPEG). One run of 12 s for each limit. `scripts/5NND-shared-limit.py` set `DeviceLinkThroughputLimit`
and read the byte counter of the Ethernet port each 10 ms.

| Limit | On the wire, mean | Highest in 0.1 s | `CSI0` | `CSI1` | USB | Lost |
|---|---|---|---|---|---|---|
| 900 Mbit/s | 332 Mbit/s | 377 Mbit/s | 56 Mbit/s | 149 Mbit/s | 114 Mbit/s | 0 |
| 300 Mbit/s | 256 Mbit/s | 271 Mbit/s | 53 Mbit/s | 79 Mbit/s | 114 Mbit/s | 0 |
| 250 Mbit/s | 236 Mbit/s | 243 Mbit/s | 52 Mbit/s | 60 Mbit/s | 113 Mbit/s | 0 |
| 200 Mbit/s | 195 Mbit/s | 201 Mbit/s | 50 Mbit/s | 48 Mbit/s | 88 Mbit/s | 38, 5 and 328 |

- With 300 and 250 Mbit/s, the USB camera keeps the rate that it needs. An equal split would give it 100 and 83 Mbit/s.
- With 200 Mbit/s the images do not fit. The USB camera, which has the largest stream, loses the most.
- The highest rate in 0.1 s is at most 201 Mbit/s with a limit of 200. The counter also holds the packet headers.

## Limits

- One board and one short run for each limit.
- The tracked script takes the address and the key as arguments. In this state it did not run.
