# TT2S — The H.264 stream names its range and its matrix

**Status:** accepted, 2026-12-26 (user). Stays accepted: [`specs/phase2-csi.md`](../../specs/phase2-csi.md#4-encoding) states its rule, and that spec is not
in the normative documents of `kit.toml` yet.

## Decision

1. The SPS of each H.264 stream gives `video_full_range_flag` 1 and `matrix_coefficients` 5 (BT.601).
2. The bridge names no primaries and no transfer. They stay 2, unspecified.
3. This applies to MPP (`prep:colorrange` 2, `prep:colorspace` 5) and to the x264 test encoder. When an older MPP has no such key,
   the encoder runs without it.

## Reason

- The luma is the 8-bit luma of the sensor, from 0 to 255. A stream that does not say so is limited range for a decoder. Then the
  greys get too much contrast.
- A container can also carry the range. But Firefox uses only what the stream names. So the fix is in the stream, and each player
  shows a recording correctly.
- When the stream also names the primaries and the transfer, Firefox takes the BT.709 matrix for a BT.601 stream.

## Consequences

- A stream of a bridge from before this change keeps the fault in such a player.
- The picture data does not change. Only the SPS does.
- A program that decodes the stream to a limited-range format can now convert the luma. It must ask for full range. The
  loopback test does so: FFmpeg 5.1 converts at `-pix_fmt nv12` without it.

## Evidence

- Code fact: `h264e_sps_update` of MPP puts the two values into the VUI of the SPS, in
  [`h264e_sps.c`](https://github.com/rockchip-linux/mpp/blob/9b56348cc61393c84662e6d6dd78feae67773a36/mpp/codec/enc/h264/h264e_sps.c#L225-L241).
  The two values that stay unset are "unspecified" by default.
- The loopback test `tests/loopback_h264.rs` reads the four values from a stream of the x264 test encoder.
- No Aura made a stream with these keys yet.
- The behaviour of Firefox comes from the colour test of the page player of SkellyMedia, on Windows, 2026-12-26.

## Alternatives rejected

- **A patch of the stream in the player.** Other players of the same file stay wrong (user).
