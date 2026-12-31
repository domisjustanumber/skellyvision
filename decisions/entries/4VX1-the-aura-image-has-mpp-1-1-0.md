# 4VX1 — The Aura image has the encoder library MPP 1.1.0, not the one of the SDK

**Status:** accepted, 2026-12-30 (user: use the newest libraries, after a test of the encoder library. The details are
of the implementation).

## Decision

1. `tools/build_aura_image.py` puts the source of MPP 1.1.0 from Rockchip in the SDK. A commit ID gives the exact
   source.
2. A change of the version builds only the media part of the SDK again.

## Reason

- The SDK has MPP 1.0.11 of September 2025. The user wants the newest libraries. The release notes of 1.1.0 name no
  security fix.
- The bridge calls only the public functions of MPP, and they are the same in the two versions.

## Evidence

Measured on 2026-12-30 on a LuckFox Aura with the image `0.1.0+g8f78fe8` (encoder driver of the SDK 202611), with a
bind mount of the library. Two CSI cameras with H.264 (OV9281 at 120 fps, IMX219 at 30 fps) and a USB camera streamed
to `4NGP-stream-receive.py`. Three runs for each version: one of 40 s and two of 14 s, one version after the other.

| | MPP 1.0.11 | MPP 1.1.0 |
|---|---|---|
| Frames of the three cameras | 18 353 | 18 372 |
| Frames lost before the receiver | 0 | 0 |
| OV9281, Mbit/s | 9.8 to 17.2 | 8.1 to 11.4 |
| IMX219, Mbit/s | 155.8 to 158.7 | 156.6 to 157.3 |
| CPU time of the bridge in 40 s | 30.0 s | 28.9 s |

The receiver dropped 5 frames in one run with 1.0.11, while the computer did a build. The rate of the OV9281 changes
from run to run with each version.

## Alternatives rejected

- The branch `develop` of MPP. It has no release.
