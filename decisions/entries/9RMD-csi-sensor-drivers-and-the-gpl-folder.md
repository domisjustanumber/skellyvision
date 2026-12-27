# 9RMD — CSI sensor drivers, and one GPL-2.0 folder for the kernel parts

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q6, Q10, Q17 and Q18), with a driver
correction at landing, 2026-12-21. Absorbed into
[`specs/phase2-csi.md#1-goal-and-scope`](../../specs/phase2-csi.md#1-goal-and-scope),
[`specs/phase2-csi.md#2-cameras-and-hardware`](../../specs/phase2-csi.md#2-cameras-and-hardware),
[`specs/phase2-csi.md#11-build-steps`](../../specs/phase2-csi.md#11-build-steps),
2026-12-27 (no PR yet).

## Decision

1. The OV9281 uses the `ov9282` driver of Linux v6.6, which has 8-bit output and the compatible
   string `ovti,ov9281`. The VEYE AR0234M and GMAX4002M use the VEYE `mvcam` driver (kernel 6.1),
   ported to the Aura kernel, with exposure and gain added as V4L2 controls.
2. The kernel parts (driver copies and ports, device tree, config fragments) are in the folder
   `kernel/` of this repository. Each file is GPL-2.0-only, with an SPDX tag. The bridge program
   stays MIT.
3. The driver port keeps the trigger mode and trigger source controls working, for Phase 3. The
   OV9281 FSIN wiring is documented in Phase 3.
4. No ISP and no rkaiq: manual exposure and gain only.
5. An offer of the `mvcam` port to VEYE comes later, only on the word of the user.

## Reason

- The bridge needs 8-bit mono output for the flat-chroma path ([ADR-7CBK](7CBK-flat-chroma-all-intra-h264-for-csi.md)).
- VEYE has no driver for the RV1126B, so a port is needed.
- One folder keeps the GPL boundary clear.

## Evidence

- Code fact: `drivers/media/i2c/ov9282.c` of the Rockchip kernel `develop-6.1` has one mode,
  1280x720, with `MEDIA_BUS_FMT_Y10_1X10` only, and only the compatible string `ovti,ov9282`.
  `ov9281.c` of Rockchip has 1280x800 with `MEDIA_BUS_FMT_Y10_1X10` only. The `ov9282.c` of
  Linux v6.6 has `MEDIA_BUS_FMT_Y8_1X8`, three modes and `ovti,ov9281`. So the first round's
  choice of "`ov9282` from the SDK kernel" changes to the v6.6 copy.

## Alternatives rejected

- **The 10-bit Rockchip drivers with a conversion to 8 bits.** A CPU conversion of each frame
  breaks the path with no copy.
