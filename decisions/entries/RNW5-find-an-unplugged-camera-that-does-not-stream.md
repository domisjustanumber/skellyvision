# RNW5 — The bridge finds an unplugged camera that does not stream

**Status:** accepted, 2026-12-22 (user, in words: "fix the camera absent issue"). Absorbed into
[`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-22 (at landing, before the first push; no PR yet).

## Decision

1. While a camera does not stream, the bridge asks each second if it is still there. When it is gone,
   `BridgeCameraStatus` is `Absent`, and the bridge looks for it again.
2. When a start fails and the bridge then cannot open the camera, the status is `Absent` and not `Error`.
3. On Linux, a USB camera is gone when `VIDIOC_QUERYCAP` on its node gives ENODEV. The other capture
   modules say that the camera is there.
4. A channel whose camera is `Absent` takes no share of `DeviceLinkThroughputLimit`, also when a receiver
   started it.

## Reason

- A camera that does not stream gives no error when it is unplugged. The status stayed `Ready` until a
  receiver started the channel. It was then `Error`.
- A receiver uses the status to tell the user which cameras are there
  ([ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md)).
- A receiver can start each channel, also one with no camera. In a test with two absent cameras of four,
  each stream had a limit of 225 Mbit/s, and a CSI camera that sent 182 Mbit/s lost 3 frames of 1,673.

## Consequences

- On Windows, an unplugged camera that does not stream still has the status `Ready`. After a receiver
  starts it, the status is `Absent`.
- A CSI camera cannot be unplugged with the power on, so the check does not apply to it.

## Evidence

- LuckFox Aura with the image of commit `f23abfc`: an ELP AR0234 on the USB-C port was unplugged while no
  receiver had control. The status in the log of the bridge stayed 1 (`Ready`), and was 4 (`Error`)
  after a receiver started the channel.
- The fixed program on the same board: the ELP was connected and unplugged two times on the USB-C port with
  no receiver. The status was `Ready` or `Absent` at the next log line of each change. The status stayed
  `Absent` while a receiver started the channel of the unplugged camera.
- The image of commit `344953b`, two CSI cameras and two absent cameras, a receiver on the four channels,
  `throughput_limit_mbps = 500`, 16 s, one run: no lost frame. The pacing rate of one CSI camera was 217 to
  219 Mbit/s. A share for four channels is 125 Mbit/s.
- `src/camera/mod.rs` has a test with a camera that goes and comes back, with a stream and without one.

## Alternatives rejected

- **Udev events.** They need one more library, and exist on Linux only.

## Open work

See [open-work.md](../open-work.md).
