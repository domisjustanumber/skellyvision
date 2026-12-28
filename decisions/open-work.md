# Open work

This file holds the open work of the [decision log](README.md). Read the items that apply to your
task. Delete an item when its work is done. The PR that closes an item records the result.

## Kit

- Ask the kit in freemocap/project to stop linking skippable skills (`verify-on-other-systems`,
  `ui-style-system`) in its block `skill-sources`. Then remove `.agents/skills/README.md#skill-sources`
  from `skip` in `kit.toml` and take the block again ([ADR-KS9F](entries/KS9F-move-to-the-kit-1-0-0-layout.md)).

## LuckFox Aura image

- Before the first release: make a permanent RAUC key, put it in the secrets `AURA_RAUC_KEY` and
  `AURA_RAUC_CERT`, and keep a safe copy. Without it, each CI run makes a new key, and a device takes no
  bundle of a later run ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Before the first release, and after the user decides on
  [ADR-613B](entries/613B-licences-of-the-aura-image-and-the-programs.md): build the image without the
  Rockchip parts that the bridge does not need, and make the source files of the release.
- A service on the device that gets new signed bundles from the GitHub releases and gives them to
  RAUC ([ADR-S83C](entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md)).
- Find why the Aura starts again after `poweroff`. With a computer on the USB-C port, it was back on USB
  approximately 11 s after the command, in 4 of 4 tries. With no computer on that port, it answered a
  ping again after 27 s, in 1 of 1 try. The Wi-Fi driver and `CONFIG_PANIC_TIMEOUT` are not the cause.
  Look at the power chip (RK801) and its start when the supply is connected. `halt` stops the board, and
  it stays stopped.
- Test channels with `usb = "any"` with two USB cameras and a real move of a cable, on the Aura and on
  Windows ([ADR-H7MK](entries/H7MK-a-usb-camera-on-any-port.md)).

## Packet pacing

- Give a warning at the start of the bridge and in `check-net` when fq has a `flow_limit` below the packets
  of a frame ([ADR-VDC0](entries/VDC0-frames-of-more-than-100-packets-need-a-flow-limit.md)).

## Clock sync

- Check the constant error of the timestamp latch against a true reference, for example the LED test. The
  comparison with PTP on a laptop has software timestamps ([ADR-XH7J](entries/XH7J-receive-delay-of-the-aura-ethernet-driver.md)).
- Test the timestamp latch on macOS. Then test two Auras, first with a switch that has no
  PTP support. The sequence is in [ADR-ZQB8](entries/ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md).

## Camera status

- On Windows, unplug a camera that does not stream, and check that its status becomes `Absent`. The check
  is built and answers correctly for each USB camera that Windows knows, but no camera was unplugged in a test
  ([ADR-RNW5](entries/RNW5-find-an-unplugged-camera-that-does-not-stream.md)).

## Receiver

- The viva-genicam fork and SkellyCam: send the packet to the stream port again while a stream is open
  ([ADR-4ZE9](entries/4ZE9-the-receiver-keeps-its-firewall-open.md)).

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

- Check the other facts of
  section 12 of the spec.
- Add H.264 block assembly to the viva-genicam fork.
- Build steps 2b, 3, 4 and 5 of the spec.
