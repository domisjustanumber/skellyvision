# B3K8 — Two OV9281 cameras stream over CSI at the same time

**Status:** evidence, 2026-12-21 (agent, second CSI camera on the board).

## Decision

This entry holds measurements and code facts. It decides nothing.

## Evidence

### Setup

- The board had the stock LuckFox image, kernel 6.1.141. One OV9281 module was on `CSI0`, and one with
  a different lens was on `CSI1`.
- `CSI0` used the trial module of [ADR-BDC0](BDC0-ov9281-over-csi-on-the-luckfox-aura.md).
- `CSI1` used `kernel/drivers/media/i2c/ov9282.c` of this repository, built as a module. This was the first
  run of this file on hardware.
- A device tree overlay turned on `CSI1` while the system ran. It was applied through
  `/sys/kernel/config/device-tree/overlays`. Its nodes are the nodes of
  `kernel/dts/rv1126b-aura-csi1-ov9281.dtsi`, but the DTS file itself was only compiled.

### Measurements

The mode was 1280x800 at 120 fps, 2000 µs exposure. `gige-bridge record` ran once for each camera, with 240
frames. Then `gige-bridge run` streamed both cameras to a laptop for 24 s, with `gige-bridge rx`.

| Camera | Alone | Together, received | Median frame | Lost, incomplete or sent again |
|---|---|---|---|---|
| `CSI0` | 120.01 fps | 119.53 fps, 2,869 frames | 69 kB | 0 |
| `CSI1` | 119.84 fps | 119.53 fps, 2,871 frames | 47 kB | 0 |

- No sequence number was missing in the two recordings.
- The bridge used about 60 % of one CPU core for both cameras. The SoC was at 46 °C.
- The two streams together were 110 Mbit/s.
- One frame of each camera was decoded and looked at. Both were sharp pictures with no damage.

### Facts

- `CSI1` is `csi2_dphy3`, `mipi2_csi2` and `rkcif_mipi_lvds2`, on I2C bus 3 with the enable pin GPIO4_B1.
- The overlay linked the sensor with no error, because the driver was loaded first and the whole CSI
  port was new. `CSI0` cannot use this method, because the stock device tree already turns it on.

### Limits

- There was one run for each number, and no run longer than 24 s.
- The two cameras are not synchronized. The offset of the timestamps is not known.
- The scenes were dark, so the frames were small.

## Open work

See [open-work.md](../open-work.md).
