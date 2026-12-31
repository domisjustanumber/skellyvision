# Kernel parts for CSI cameras (GPL-2.0)

This folder holds the kernel parts that CSI capture on the LuckFox Aura needs
(spec [`phase2-csi.md`](../specs/phase2-csi.md#3-capture-path)). Each file in this folder is
GPL-2.0-only, because the Linux kernel is GPL-2.0. Each file has an SPDX tag. The text of the
licence is in [`LICENSES/GPL-2.0-only.txt`](../LICENSES/GPL-2.0-only.txt). The bridge program is
MIT and does not include these files.

| File | What it is |
|---|---|
| `drivers/media/i2c/ov9282.c` | The `ov9282` sensor driver of Linux v6.6, with the changes below. It also drives the OV9281. |
| `drivers/media/i2c/imx219.c` | The `imx219` sensor driver of the Rockchip kernel, with the changes below |
| `dts/rv1126b-aura-stock-cameras-off.dtsi` | Removes the two cameras of the LuckFox board DTS from the first CSI port |
| `dts/rv1126b-aura-csi0-ov9281.dtsi` | The device tree of one OV9281 module on the first CSI port, captured by VICAP with no ISP |
| `dts/rv1126b-aura-csi1-ov9281.dtsi` | The same for the second CSI port. The two files can be used together. |
| `dts/rv1126b-aura-csi1-imx219.dtsi` | Adds one Raspberry Pi Camera Module 2 to the second CSI port, through the ISP. Include it after the file above. |
| `dts/rv1126b-aura-watchdog.dtsi` | Turns on the hardware watchdog |
| `config/csi.config` | The kernel config fragment that builds the drivers |

## The OV9281 driver

The Rockchip kernel (`develop-6.1`) has two drivers for this sensor, and neither gives 8-bit
output:

- `ov9282.c` of the Rockchip kernel is an older copy of the mainline driver. It has one mode,
  1280x720, with 10-bit output only, and it does not know the compatible string `ovti,ov9281`.
- `ov9281.c` of Rockchip has one mode, 1280x800, with 10-bit output only.

The `ov9282` driver of Linux v6.6 adds 8-bit output (`MEDIA_BUS_FMT_Y8_1X8`), the modes
1280x800, 1280x720 and 640x400, and the compatible string `ovti,ov9281`. The bridge needs 8-bit
output, so this folder holds that driver, with changes. The source is the tag v6.6 of the Linux kernel
(commit `ffc253263a1375a65fa6c9f62a893e9767fbebfa`), file `drivers/media/i2c/ov9282.c`, with the
SHA-256 `86cba11a50c0e5a39dbac577e6dc16fc2d76cc565a651301de9acb2b1a872f9f`.

The changes to the v6.6 driver, from the tests on the Aura
([ADR-BDC0](../decisions/entries/BDC0-ov9281-over-csi-on-the-luckfox-aura.md)):

- `.probe_new` replaces `.probe`, because the I2C probe of kernel 6.1 has two arguments.
- `get_mbus_config` and `g_frame_interval` are new. The CSI receiver and VICAP need them. VICAP does
  not need the private Rockchip ioctls (`RKMODULE_*`).
- `V4L2_SEL_TGT_CROP_BOUNDS` gives the size of the picture. VICAP does not take the 8-pixel border
  of the pixel array.
- The 8-bit pixel rate is 192 MHz, not 200 MHz. The PLL values of the driver give 192 MHz.

The driver must be built into the kernel. When the device tree has the sensor at the start, VICAP
does not link a sensor whose driver loads later. A device tree overlay that turns on the whole CSI port
after the driver is loaded does work ([ADR-B3K8](../decisions/entries/B3K8-two-ov9281-over-csi-at-once.md)).

## The IMX219 driver

The source is `drivers/media/i2c/imx219.c` of the Rockchip kernel (6.1.141) in the LuckFox SDK `Luckfox_Aura_SDK_202611`, with
the SHA-256 `357f80c87de6eea2644610c281a558f12609a975d33ac393100bee0430f6f243`. It has 8-bit Bayer
output, 2 lanes and a clock of 24 MHz. The changes
([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)):

- `get_mbus_config` and `g_frame_interval` are new, as in the OV9281 driver. The clock mode comes from the
  property `clock-noncontinuous` of the device tree.
- `V4L2_SEL_TGT_CROP_BOUNDS` gives the size of the picture, as in the OV9281 driver.

Use only the mode 1920x1080. The mode 1640x1232 needs a longer line, which this driver does not set.
The driver must also be built into the kernel.

## Use with the Aura SDK

`tools/aura_image.py` does steps 1 to 3 for the image of
[`images/luckfox-aura`](../images/luckfox-aura/README.md). Do them by hand for another image.

1. Copy the two drivers of `drivers/media/i2c/` over the files of the same path in the kernel of the SDK.
2. Add the lines of `config/csi.config` to the kernel config of the SDK.
3. Include `dts/rv1126b-aura-stock-cameras-off.dtsi`, and then `dts/rv1126b-aura-csi0-ov9281.dtsi`, `dts/rv1126b-aura-csi1-ov9281.dtsi` or both at the end of the board DTS of the Aura. For the IMX219, include `dts/rv1126b-aura-csi1-imx219.dtsi` after the file of the second port.
4. Build the image, then run `gige-bridge record --csi-video /dev/videoN --frames 30 --out DIR`
   on the Aura. `media-ctl -p` shows which video node is `stream_cif_mipi_id0`.

## The kernel source

The image does not use the kernel source of the SDK. `tools/aura_kernel.py` makes the source: the Rockchip kernel
(6.1.172) with the later fixes of kernel.org, now to 6.1.197
([ADR-A1P4](../decisions/entries/A1P4-the-aura-image-has-its-own-kernel-source.md)). `update/clashes.patch` holds the
files where the two clash, and `update/wifi-driver.patch` changes the Wi-Fi driver of the SDK for the new kernel.

To take a newer version:

1. Set the commit IDs in `tools/aura_kernel.py`.
2. Do the steps of `merge()` by hand, and correct each clash in a file that the Aura uses.
3. Write the difference to the Rockchip files in `update/clashes.patch`, and the ID of the new tree in `TREE`.
4. Build the image, and test it on an Aura.

## Later parts

The port of the VEYE `mvcam` driver (build step 3), the GMAX4002M (step 4) and the boot-time
sensor detection (step 5) add their files to this folder.
