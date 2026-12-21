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
