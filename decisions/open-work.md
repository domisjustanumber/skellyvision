# Open work

This file holds the open work of the [decision log](README.md). Read the items that apply to your
task. Delete an item when its work is done. The PR that closes an item records the result.

## Kit

- Ask the kit in freemocap/project to stop linking skippable skills (`verify-on-other-systems`,
  `ui-style-system`) in its block `skill-sources`. Then remove `.agents/skills/README.md#skill-sources`
  from `skip` in `kit.toml` and take the block again ([ADR-KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md)).

## LuckFox Aura image

- Put the script that builds the image on a computer in `tools/`, with a test and its steps in
  [`images/luckfox-aura/README.md`](../images/luckfox-aura/README.md). Today the README gives the CI job only
  ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Before the first release: make a permanent RAUC key, put it in the secrets `AURA_RAUC_KEY` and
  `AURA_RAUC_CERT`, and keep a safe copy. Without it, each CI run makes a new key, and a device takes no
  bundle of a later run ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Before the first release: find what the licences of the image ask for (the kernel, Buildroot and the
  Rockchip files), and put the licence texts of the crates in the archives
  ([ADR-K9QQ](entries/K9QQ-ci-builds-and-tag-releases-of-the-programs.md)).
- A service on the device that gets new signed bundles from the GitHub releases and gives them to
  RAUC ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Find why the Aura starts again after `poweroff`. With a computer on the USB-C port, it was back on USB
  approximately 11 s after the command, in 4 of 4 tries. With no computer on that port, it answered a
  ping again after 27 s, in 1 of 1 try. The Wi-Fi driver and `CONFIG_PANIC_TIMEOUT` are not the cause.
  Look at the power chip (RK801) and its start when the supply is connected. `halt` stops the board, and
  it stays stopped.

## Packet pacing

- Test kernel pacing with frames of more than 100 packets, with `flow_limit 100` and with
  `flow_limit 10000`. If the first test loses packets, add `flow_limit 10000` to the fq command in the
  messages of `src/app.rs` and `src/main.rs` and in `docs/phase1-test-plan.md`
  ([ADR-Q5NX](entries/Q5NX-kernel-packet-pacing-in-the-aura-image.md)).

## Clock sync

- Check the constant error of the timestamp latch against a true reference, for example the LED test. The
  comparison with PTP on a laptop has software timestamps ([ADR-XH7J](entries/XH7J-receive-delay-of-the-aura-ethernet-driver.md)).
- Test an Aura that follows a PTP master, and the loss and the return of the master during a stream. When
  [ADR-H7JV](entries/H7JV-the-bridge-runs-ptp4l-and-smooths-its-clock.md) is accepted, put its rules in sections 6, 7 and 9 of the Phase 1 spec.
- Then test the timestamp latch on Windows and macOS. Then test two Auras, first with a switch that has no
  PTP support. The sequence is in [ADR-ZQB8](entries/ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md).

## Camera status

- On Windows, find a camera that is unplugged while it does not stream ([ADR-RNW5](entries/RNW5-find-an-unplugged-camera-that-does-not-stream.md)).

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
- Check the other facts of
  section 12 of the spec.
- Add H.264 block assembly to the viva-genicam fork.
- Build steps 2a, 2b, 3, 4 and 5 of the spec.
