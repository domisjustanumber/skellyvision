# 8S6F — A camera that is missing at the start keeps its channel, and the others work

**Status:** accepted, 2026-12-22 (user; the agent proposed it after a start of the LuckFox Aura with one
CSI camera). Absorbed into
[`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-22 (at landing, before the first push; no PR yet).

## Decision

1. The bridge starts when a camera of the config does not open. It logs a warning with the reason. An
   error in the config file still stops the bridge.
2. The channel of the missing camera stays. Its `BridgeCameraStatus` is `Absent` (0). Its registers have
   one mode, from the config. Each other camera keeps its channel number.
3. The bridge looks for a missing camera each second. When the camera appears, the bridge starts again
   to use it, but only when no application has control.
4. The bridge does not look for a missing CSI camera. The kernel finds a CSI sensor only when the board
   starts.
5. Section 9 of [the Phase 1 spec](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug)
   has these rules.

## Reason

- The bridge stopped with an error when one camera did not open. The start-up script started it again
  each 5 s, so the other camera never streamed.
- [ADR-PMR0](PMR0-camera-mapping-by-usb-port-and-hot-plug.md) says that a lost camera must not stop the
  others, but only for a camera that disappears during streaming.
- A receiver uses the channel number to identify a camera. A change of numbers gives the frames of one
  camera to the calibration of another.
- The bridge makes the XML at the start from the modes of each camera. So a camera that appears later
  needs a new start. This must not stop a recording.
- Each open of a CSI port with no sensor writes two errors in the kernel log.

## Consequences

- A wrong `usb_port` in the config gives a warning and not a stop.
- A receiver can start the channel of a missing camera. It gets no frames. It must read
  `BridgeCameraStatus` to know the reason.
- With no camera at all, the bridge answers a discovery and has only channels with the status `Absent`.

## Evidence

- LuckFox Aura with the image of commit `437daa2`, and no camera on `CSI0`: the board started, and the
  driver reported error -5 for that sensor. The bridge stopped again and again.
- The same board with this change: `CSI1` gave 1,678 frames at 119.9 fps in 14 s, with no missing
  frame. `CSI0` gave none. There was one run.
- The image of commit `d9cd62a` with no camera on the two ports: the board started and marked its slot
  good. The bridge ran with no manual step, a receiver took control, and the two channels gave no
  frames. The bridge did not stop. There was one run.
- `tests/missing_camera.rs` tests the channel, the status, the stream of the other camera, and the wait
  for the release of control.

## Alternatives rejected

- **Leave out the channel of the missing camera.** The numbers of the other channels then change.
- **Change the XML while the bridge runs.** A receiver can have read the old XML.

## Open work

See [open-work.md](../open-work.md).
