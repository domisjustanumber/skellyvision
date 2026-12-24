# VC49 — The LuckFox Aura image has the CSI cameras and can start the bridge

**Status:** accepted, 2026-12-22 (user, after the tests on the board). It is not absorbed: no normative
document covers the image of the Aura.

## Decision

1. `tools/aura_image.py` puts the parts of `kernel/` in the SDK kernel: the `ov9282` driver, built in,
   and an OV9281 on each of the two CSI ports. It removes the `imx415` and the `mia1321` of the LuckFox
   board DTS.
2. The aarch64 program has the feature `rockchip`, in the release files and in the image.
3. The start-up script `S60gige-bridge` starts the bridge when `/userdata/bridge.toml` is there. With no
   file, it does nothing. It starts the bridge again 5 s after the bridge stops.
4. udev rules give fixed names to the nodes of each connector: `/dev/csi0-video`, `/dev/csi0-sensor`,
   `/dev/csi1-video` and `/dev/csi1-sensor`. The image has an example config with these names.
5. The script `S21appinit` replaces the LuckFox script of the same name. It loads the kernel modules of
   the board. It does not start the LuckFox demo program `rkipc` and its web server.
6. One folder is the last overlay of the SDK (`RK_POST_OVERLAY`). It holds the files of the LuckFox
   overlay and then the files of this repository.
7. Root is the owner of each file in the root file system (`mksquashfs -all-root`).
8. `/lib/firmware` is a link to `/run/firmware`. `S21appinit` makes that folder, because the LuckFox
   module script copies the Wi-Fi firmware to `/lib/firmware` at each start.
9. The kernel starts again 5 s after a panic (`CONFIG_PANIC_TIMEOUT=5`).
10. The udev rules are in `/lib/udev/rules.d`.
11. A udev rule connects the USB gadget (adb) again each time that the USB-C port changes to device mode
   (`/usr/lib/skellyvision/bind-usb-gadget`).
12. CI compares the files and the owners in the finished image with the overlay
   (`tools/check_image_rootfs.py`).

## Reason

- VICAP links a sensor only when its driver is there at the start of the kernel
  ([ADR-BDC0](BDC0-ov9281-over-csi-on-the-luckfox-aura.md)).
- The `mia1321` has the I2C address of the OV9281. VICAP also waits for each sensor of the device tree.
- `rkipc` takes the first CSI camera when it finds one. The bridge then cannot use it.
- The numbers of `/dev/videoN` and `/dev/v4l-subdevN` depend on the sequence of the start.
- The bridge stops with an error when the interface has no address yet. A new start corrects this.
- The packaging step of the SDK writes its own `S21appinit` after Buildroot copies the overlay.
- The SDK skips the last overlay when `RK_POST_OVERLAY` has more than one name.
- The build does not run as root, so its files have the owner of the build user. sshd does not start
  when root is not the owner of `/var/empty`. The LuckFox script corrects the owner at each start. It
  cannot do this on a read-only root file system.
- With no firmware, the Wi-Fi driver `skw_sdio_lite` uses a null pointer about 10 s after the start, and
  the kernel panics. The stock kernel then stops and does not start again. So U-Boot cannot count the
  failed start, and the change to the other slot does not occur.
- The udev of the SDK has a build path as its configuration folder. It does not read
  `/etc/udev/rules.d`.
- In host mode, the kernel removes the USB device controller, and the gadget loses it. The LuckFox script
  connects the gadget only one time, at the start. So a computer did not find the board after a camera
  was on the USB-C port.
- The settings of a device are on `userdata`, so an update does not change them.

## Consequences

- The LuckFox web page, its RTSP stream and its start-up sound are not in use in this image.
- A device tree with one sensor type on each port agrees with a part of
  [ADR-K1FC](K1FC-csi-sensor-detection-at-boot.md). The image starts with two, one and no CSI cameras
  ([ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md)).
- The image does not start the bridge until a person or a tool writes the config file.

## Evidence

- The udev rules and the script ran on the stock image of the Aura, from a temporary folder. The four
  names pointed to the correct nodes, and the script started a test program again after an error.
- The labels of the two LuckFox cameras come from the device tree of the stock image.
- `tools/tests/test_aura_image.py` runs the scripts under `sh`, `bash` and BusyBox.
- The first build of this image had the `S21appinit` of LuckFox, and 7,231 files with the owner 1000.
  The checks of the names only did not show this. The image of
  [ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md) has the same build steps.
- The first image on a board (commit `f6fce9e`) started, and then the kernel stopped. A diagnostic
  start-up script on the board, with `panic_on_oops` off, showed the read-only error of the firmware
  copy, the null pointer in `skw_recovery_mode` and no `/dev/csi*` names. All start-up scripts ended
  7.3 s after the start of the kernel. The logs were not kept in git.
- The image of commit `f23abfc`: a person changed the USB-C cable from a computer to a USB camera, and
  back after approximately 10 minutes. The bridge used the camera, and the computer then found the board
  with no restart. There was one run.

## Alternatives rejected

- **Start the bridge always, with a default config.** A device with USB cameras then gets a bridge that
  stops again and again.
- **The `RkLunch` script with no `rkipc` program.** The script also writes to the read-only root file
  system.

## Open work

See [open-work.md](../open-work.md).
