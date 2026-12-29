# 8WXC — Use the ISP with fixed parameters for a colour CSI camera

**Status:** accepted, 2026-12-29 (user, colour camera task). Absorbed into
[`specs/phase2-csi.md`](../../specs/phase2-csi.md#csi-cameras-and-hardware-h264-phase-2-spec) and
[`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam), 2026-12-29 (at landing; no PR yet).

## Decision

1. The first colour CSI camera is the Raspberry Pi Camera Module 2 with the IMX219. It is for tests of
   colour H.264. It has a rolling shutter, so do not use it for motion capture or calibration.
2. The raw picture goes through the ISP of the RV1126B, and the encoder reads the NV12 picture of the ISP
   with no copy. The bridge does not convert a raw picture on the CPU.
3. The bridge sends one fixed set of ISP parameters before the stream starts: black level, white-balance
   gains, debayer, colour matrix, gamma, and RGB to full-range BT.601 Y'CbCr. The two white-balance gains are
   in the config. The other values are constants for each sensor.
4. There is no `rkaiq` and no tuning file of Rockchip. Do not copy a value from such a file. Exposure, gain
   and white balance are manual.
5. The kernel gets the `imx219` driver of the SDK kernel with three additions: `g_frame_interval`,
   `get_mbus_config`, and the size of the mode at 0,0 as `CROP_BOUNDS`. It goes in `kernel/`, as each driver.
6. The device tree describes the IMX219 and the OV9281 on the same port, by the rule of
   [ADR-K1FC](K1FC-csi-sensor-detection-at-boot.md).
7. The first mode is 1920x1080. It is a crop with no binning. The mode 1640x1232 needs a longer line first.
8. `PixelFormat` of a colour source is `YCbCr420_8_YY_CbCr_Semiplanar` (0x020C0112). The config value of
   `pixel_format` chooses the colour path. The default stays `Mono8`, and a `Mono8` source does not change.
9. The chroma of a colour source is real. The flat chroma of
   [ADR-7CBK](7CBK-flat-chroma-all-intra-h264-for-csi.md) applies only to `Mono8`. The contract with the
   receiver gets one sentence for this.
10. The timestamp of a colour frame comes from the frame start at the ISP. It is the time of the first row.
    Measure the offset of the model for this path.
11. When MPP returns an empty frame, the bridge drops that frame, sets the QP to the highest value of its
    range, and goes on. This applies to each camera.

This entry supersedes [ADR-9RMD](9RMD-csi-sensor-drivers-and-the-gpl-folder.md),
because rules 3 and 4 change its item 4 (no ISP). The other rules of that entry stay, as these headings state them:
[cameras and hardware](../../specs/phase2-csi.md#2-cameras-and-hardware) and
[build steps](../../specs/phase2-csi.md#11-build-steps).

## Reason

- No camera tested colour H.264.
- The ISP makes the picture in hardware. A conversion on the CPU is less work now, but it uses CPU time
  for each frame, gives less detail, and is no base for a colour product.

## Consequences

- The colour matrix and the default gains are the values of Raspberry Pi. The ISP applies them as calculated
  ([ADR-1JD7](1JD7-the-isp-applies-fixed-parameters-as-calculated.md)). The user accepted the colours
  with no check against a correct colour chart.
- The colours are correct only for the light of the white-balance gains.
- A Camera Module 2 with `IMX355` on its board has a different sensor
  [@raspberrypi-camera-module-2]. It needs a different driver.

## Evidence

Camera: [ADR-1KXF](1KXF-the-bridge-streams-the-imx219-in-colour.md). Encoder, 2026-12-29, on one LuckFox Aura, MPP `060aa300`, `gige-bridge` in release mode with the feature
`rockchip`, no camera stream:

- Colour: the test `encodes_colour` of `src/camera/linux/csi/dma_heap.rs` encodes a synthetic picture of 12
  colour patches at 1920x1080. `ffmpeg` 9.0.2 decodes it to RGB with the range and the matrix of the SPS. The
  middle of each patch is within 2 of 255. One run of 10 pictures.
- Speed at 1920x1080: the test `encoder_budget`, as in
  [ADR-VYB4](VYB4-the-encoder-budget-of-the-aura.md), in Mpx/s for all streams together. Two runs.
  The first run stopped at noise 256 in the chroma. The values after it have one run.

| Chroma | Streams | Noise 4 | Noise 16 | Noise 256 |
|---|---|---|---|---|
| Flat | 1 | 280 to 282 | 284 | 228 to 229 |
| Flat | 2 | 333 | 332 to 333 | 329 to 330 |
| Real | 1 | 280 to 281 | 274 | 141 |
| Real | 2 | 332 | 333 | 219 |

- With random values in luma and chroma (noise 256), the first frame of each stream was larger than the output
  buffer of MPP (`mpp_enc_check_pkt_buf` in `mpp_enc_impl.cpp`: one byte for each pixel). MPP then returns an
  empty frame, and the QP rule of [ADR-5V0M](5V0M-the-bridge-sets-the-qp-of-each-frame.md) took it for a small
  frame. With rule 11, each stream lost one frame and went on.

Code facts, in the kernel 6.1.141 of the LuckFox SDK `Luckfox_Aura_SDK_202611`:

- `drivers/media/i2c/imx219.c` has 8-bit Bayer output, 2 lanes and a clock of 24 MHz. It has no
  `g_frame_interval` and no `get_mbus_config`, and its `CROP_BOUNDS` is always 3280x2464 at 8,8. VICAP gives an error
  without the first one, and uses `CROP_BOUNDS` as the picture area (`cif/capture.c`).
- `isp/isp_params_v35.c`: without a parameter buffer, black level, gains, matrix and gamma are off. The other
  steps work.
- The SDK has ISP35 tuning files for seven sensors, none for the IMX219. No licence text was found.
- One line of the IMX219 takes 18.9 µs, 1080 lines 20.4 ms.
- Linux v6.18 uses a line of 3560 pixels for its binned modes
  ([`imx219.c`](https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/media/i2c/imx219.c#L77-L78)).
  The SDK driver uses 3448 for them.
- The start values are from the tuning file of Raspberry Pi, which is BSD-2-Clause
  ([`imx219.json`](https://github.com/raspberrypi/libcamera/blob/670581c2f85fed5b4596bc19275748a7b8316579/src/ipa/rpi/vc4/data/imx219.json)):
  black level 4096 of 65536, gains of 1.65 for red and 1.49 for blue at 4600 K, and the colour matrix for 4650 K.

## Alternatives rejected

- **The ISP with `rkaiq`.** There is no IMX219 tuning file for this ISP, and the licence of the other files is not
  known ([ADR-QVN7](QVN7-the-user-adds-the-parts-with-no-licence.md)).
- **A conversion on the CPU.** See the reason.
