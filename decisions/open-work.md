# Open work

This file holds the open work of the [decision log](README.md). Read the items that apply to your
task. Delete an item when its work is done. The PR that closes an item records the result.

## Kit

- Ask the kit in freemocap/project to stop linking skippable skills (`verify-on-other-systems`,
  `ui-style-system`) in its block `skill-sources`. Then remove `.agents/skills/README.md#skill-sources`
  from `skip` in `kit.toml` and take the block again ([ADR-KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md)).

## LuckFox Aura image

- A service on the device that gets new signed bundles from the GitHub releases and gives them to
  RAUC ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Check the image on an Aura: boot, an update from A to B, and the fall-back after failed boots.
  The list is in [`images/luckfox-aura/README.md`](../images/luckfox-aura/README.md#check-on-the-hardware).
- Start `gige-bridge` at boot with its settings on `userdata`. Its start-up script must run after
  `S45fq-pacing` ([ADR-Q5NX](entries/Q5NX-kernel-packet-pacing-in-the-aura-image.md)).

## Packet pacing

- Test kernel pacing with frames of more than 100 packets, with `flow_limit 100` and with
  `flow_limit 10000`. If the first test loses packets, add `flow_limit 10000` to the fq command in the
  messages of `src/app.rs` and `src/main.rs` and in `docs/phase1-test-plan.md`
  ([ADR-Q5NX](entries/Q5NX-kernel-packet-pacing-in-the-aura-image.md)).

## Hardware tests

- Do the 10-minute runs on the LuckFox Aura again with large JPEG frames: a bright scene with much
  detail. The first runs had a median of 25 to 59 kB for each frame
  ([ADR-R2Y4](entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)).
- Do these runs again with the custom image and kernel pacing (`fq`). The first runs used the stock
  image and userspace pacing ([ADR-R2Y4](entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)).
- Measure the offset of the OV9281 and of the AR0234 with the LED test (spec section 11, test 4). No
  run has measured the error of the timestamps against the true start of exposure
  ([ADR-R2Y4](entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)).
- Do the cable check with cable 2 on a laptop, and keep the numbers. This shows if the cable loses
  frames without the port of the Aura ([ADR-41QJ](entries/41QJ-usb-3-0-cables-that-lose-frames.md)).

## CSI cameras and H.264 (Phase 2)

- Add [`specs/phase2-csi.md`](../specs/phase2-csi.md) to `NORMATIVE_DOCS` in `kit.toml`, fill in
  the kit text with `tools/kit_sync.py pull`, then absorb
  [ADR-6C6V](entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md),
  [ADR-7CBK](entries/7CBK-flat-chroma-all-intra-h264-for-csi.md),
  [ADR-9RMD](entries/9RMD-csi-sensor-drivers-and-the-gpl-folder.md),
  [ADR-4CFV](entries/4CFV-csi-timestamps-from-frame-start.md),
  [ADR-X947](entries/X947-encoder-budget-and-csi-modes.md),
  [ADR-K1FC](entries/K1FC-csi-sensor-detection-at-boot.md) and
  [ADR-27A5](entries/27A5-one-led-timing-rig.md) into it.
- Build an Aura image with the OV9281 driver built in and its device tree, and test it. The capture and
  the MPP encoder work on both CSI ports with drivers that are loaded by hand
  ([ADR-BDC0](entries/BDC0-ov9281-over-csi-on-the-luckfox-aura.md),
  [ADR-B3K8](entries/B3K8-two-ov9281-over-csi-at-once.md)). Then check the other facts of
  section 12 of the spec.
- Add H.264 block assembly to the viva-genicam fork.
- Build the aarch64 release program with the feature `rockchip`, so that the Aura program has CSI
  capture and MPP.
- Build steps 2a, 2b, 3, 4 and 5 of the spec.
