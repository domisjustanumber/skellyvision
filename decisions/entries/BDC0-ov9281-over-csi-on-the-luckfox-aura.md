# BDC0 — The OV9281 streams over CSI on the LuckFox Aura

**Status:** evidence, 2026-12-21 (agent, first CSI tests on the board).

## Decision

This entry holds measurements and code facts. It decides nothing. The driver of
[ADR-9RMD](9RMD-csi-sensor-drivers-and-the-gpl-folder.md) stays, with the changes that
[`kernel/README.md`](../../kernel/README.md#the-ov9281-driver) lists.

## Evidence

### Setup

- The board had the stock LuckFox image, kernel 6.1.141. The camera was an OV9281 module on the
  connector `CSI0`, with 2 lanes.
- The driver was a trial module, built from the Rockchip kernel source at commit `db3b7443e` (6.1.141).
  It had the changes of `kernel/drivers/media/i2c/ov9282.c`. It also attached itself to the node of a
  different sensor in the stock device tree, and it repaired the list that is described below. These
  two parts are not in this repository. The driver file of this repository was compiled, but it did
  not run on the board.
- The bridge was the build of this branch with the feature `rockchip`. The encoder library was the
  MPP library of the image, of 2025-09-17.

### Measurements

`gige-bridge record` gave these numbers, with 480 frames and one run for each mode, 2000 µs exposure.

| Mode | Set rate | Measured rate | Jitter of the interval | Missing frames |
|---|---|---|---|---|
| 1280x800 | 144 fps | 143.85 fps | 18.0 µs | 0 |
| 1280x720 | 173 fps | 172.70 fps | 18.7 µs | 0 |
| 1280x720 | 120 fps | 119.87 fps | 16.6 µs | 0 |
| 640x400 | 312 fps | 311.01 fps | 18.4 µs | 0 |

Each set rate is the highest rate of its mode, except 120 fps. A live stream to a laptop with
`gige-bridge rx` for 45 s at 1280x800 and 120 fps gave 5,389 frames at 119.7 fps. No frame was lost,
incomplete or sent again. The bridge used about 31 % of one CPU core.

Nine sample frames were decoded with PyAV 19.1.0. Each one was one key frame, 4:2:0, with all chroma values at
128. From 250 µs to 4000 µs of exposure at the lowest gain, the mean luma increased from 18.3 to 43.6.

### Facts about the board

- `CSI0` uses the I2C bus 4. Its pin `CSI0_IO1` is GPIO4_B0, and the stock device tree uses that GPIO
  for its cameras. `CSI1` uses the I2C bus 3 and GPIO4_B1 (LuckFox schematic).
- The DMA heaps are `system` and `system-uncached`. The heaps `system-dma32` and `cma` are not there.
- The MPP library is in `/oem/usr/lib`.

### Facts about the drivers

- The 8-bit pixel rate of the sensor is 192 MHz, not the 200 MHz of the Linux v6.6 driver. The PLL
  multiplier is `0x60` for 8-bit and `0x50` for 10-bit. The frame interval gave 191.95 MHz.
- The Rockchip CSI receiver needs `get_mbus_config` from the sensor, and VICAP needs
  `g_frame_interval`. VICAP reads `V4L2_SEL_TGT_CROP_BOUNDS` as an area of the picture that the
  sensor sends.
- VICAP links a sensor only during the start of the kernel. So the sensor driver must be built in.
- At the end of the start, `__v4l2_async_notifier_clr_unready_dev()` of the Rockchip kernel walks a list of
  `v4l2_async_subdev` as a list of `v4l2_subdev`. It clears `match_type` and `asd_list.next` of
  each sensor that is missing. The trial module read these two values as 0 on the board.
- The kernel panicked when the drivers `csi2-dphy0`, `mipi0-csi2` and `rkcif-mipi-lvds` were unbound
  and bound again. The damaged list explains this, but the panic log was not kept.

### Limits

- There was one camera, one run for each number, and no run longer than 45 s.
- No LED test was made, so the offset of the timestamps is not known.
- The scene was dark or had much contrast, so the frame size of other scenes is not known.

## Open work

See [open-work.md](../open-work.md).
