# Kernel parts for CSI cameras (GPL-2.0)

This folder holds the kernel parts that CSI capture on the LuckFox Aura needs
(spec [`phase2-csi.md`](../specs/phase2-csi.md#3-capture-path)). Each file in this folder is
GPL-2.0-only, because the Linux kernel is GPL-2.0. Each file has an SPDX tag. The text of the
licence is in [`LICENSES/GPL-2.0-only.txt`](../LICENSES/GPL-2.0-only.txt). The bridge program is
MIT and does not include these files.

| File | What it is |
|---|---|
| `drivers/media/i2c/ov9282.c` | The `ov9282` sensor driver of Linux v6.6, with no change. It also drives the OV9281. |
| `dts/rv1126b-aura-csi0-ov9281.dtsi` | The device tree of one OV9281 module on the first CSI port, captured by VICAP with no ISP |
| `config/csi.config` | The kernel config fragment that builds the driver |

## The OV9281 driver

The Rockchip kernel (`develop-6.1`) has two drivers for this sensor, and neither gives 8-bit
output:

- `ov9282.c` of the Rockchip kernel is an older copy of the mainline driver. It has one mode,
  1280x720, with 10-bit output only, and it does not know the compatible string `ovti,ov9281`.
- `ov9281.c` of Rockchip has one mode, 1280x800, with 10-bit output only.

The `ov9282` driver of Linux v6.6 adds 8-bit output (`MEDIA_BUS_FMT_Y8_1X8`), the modes
1280x800, 1280x720 and 640x400, and the compatible string `ovti,ov9281`. The bridge needs 8-bit
output, so this folder holds that driver. The copy is from the tag v6.6 of the Linux kernel
(commit `ffc253263a1375a65fa6c9f62a893e9767fbebfa`), file `drivers/media/i2c/ov9282.c`, with the
SHA-256 `86cba11a50c0e5a39dbac577e6dc16fc2d76cc565a651301de9acb2b1a872f9f`.

Verify these points on the Aura:

- The driver builds on the kernel of the Aura SDK. The v6.6 driver uses the subdevice state API
  of kernel 6.1, so a build with no change is expected.
- The VICAP driver of Rockchip accepts a sensor that has none of the private Rockchip ioctls
  (`RKMODULE_*`) and no `get_mbus_config`. If it does not, the port adds these to the driver.

## Use with the Aura SDK

1. Copy `drivers/media/i2c/ov9282.c` over the file of the same path in the kernel of the SDK.
2. Add the lines of `config/csi.config` to the kernel config of the SDK.
3. Include `dts/rv1126b-aura-csi0-ov9281.dtsi` at the end of the board DTS of the Aura.
4. Check each value marked `VERIFY` in the DTS against the board DTS of the SDK and the
   schematic of the Aura: the I2C bus of the CSI connector, and the GPIO on its `CAM_GPIO` pin.
5. Build the image, then run `gige-bridge record --csi-video /dev/videoN --frames 30 --out DIR`
   on the Aura. `media-ctl -p` shows which video node is `stream_cif_mipi_id0`.

## Later parts

The port of the VEYE `mvcam` driver (build step 3), the GMAX4002M (step 4) and the boot-time
sensor detection (step 5) add their files to this folder.
