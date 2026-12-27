# 14F0 — An H.264 stream of the LuckFox Aura names full range and BT.601

**Status:** evidence, 2026-12-27 (a run on the board).

## Evidence

- The rule is that of [ADR-TT2S](TT2S-the-h264-stream-names-its-range-and-matrix.md). That entry had no stream of an Aura.
- Set-up: a LuckFox Aura with two OV9281 over CSI, 1280x800 at 120 fps, and the MPP library of 2025-09-17. The program was this
  change together with the branch `agent/code-cleanups`, with the feature `rockchip`. It ran from `/userdata`, not from the image.
- Commands, on the board: `gige-bridge run -c <config>` and
  `gige-bridge rx --device <address> --sources 0,1 --seconds 10 --packet-sizes 1500 --save-dir <folder> --save-frames 300`.
  Then, on a computer with FFmpeg, for the frames of each camera in one file:
  `ffmpeg -f h264 -i <file> -c copy -bsf:v trace_headers -f null -`.
- Each of the 300 saved frames of each camera has these values:

| Field | Value |
|---|---|
| `video_full_range_flag` | 1 |
| `matrix_coefficients` | 5 |
| `colour_primaries`, `transfer_characteristics` | 2, 2 |
| `profile_idc`, `level_idc` | 100, 42 |
| NAL units | SPS, PPS, one IDR slice |
| QP of the slice | 10 to 25 |

- The log had no "MPP has no config key" line, so this MPP library accepts `prep:colorrange` and `prep:colorspace`.
- The receiver got 1,196 and 1,197 frames in 10 s, with no incomplete frame.
- There was one run. The receiver was on the board, so the frames did not go through the Ethernet cable.
