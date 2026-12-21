# Open work

This file holds the open work of the [decision log](README.md). Read the items that apply to your
task. Delete an item when its work is done. The PR that closes an item records the result.

## Kit

- Ask the kit in freemocap/project to stop linking skippable skills (`verify-on-other-systems`,
  `ui-style-system`) in its block `skill-sources`. Then remove `.agents/skills/README.md#skill-sources`
  from `skip` in `kit.toml` and take the block again ([ADR-KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md)).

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
