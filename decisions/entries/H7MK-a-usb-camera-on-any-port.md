# H7MK — A USB camera works on any port, and it keeps its channel

**Status:** accepted, 2026-12-27 (user: the bridge must accept a camera on any USB port, as SkellyCam does; the user
also accepted the rules for the channels, which the agent chose). Absorbed into
[`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug),
2026-12-27 (no PR yet).

## Decision

1. A `[[camera]]` block can have `usb = "any"`. The bridge gives its channel a USB camera that no other
   block names, on whatever port the camera is. `usb_port` and `camera_id` stay for a person who wants
   a fixed port.
2. The bridge writes which camera had which channel in a small file (`usb_memory`). The default file is
   next to the config file.
3. A camera is the same camera when its port and its serial number are the same. It is also the same
   camera on a new port when only one connected camera and only one channel have its serial number.
4. A camera that is the same gets its channel again. A new camera gets a channel that no camera had. When
   there is none, it takes the channel of a camera that is not there.
5. The bridge looks for a change each second while no application has control. When the change lasts 3 s,
   the bridge starts again to use it.
6. This changes rule 1 of [ADR-PMR0](PMR0-camera-mapping-by-usb-port-and-hot-plug.md) for such a block.

## Reason

- A user connects a camera where there is space. A port name in a config file needs a login, and the
  name is different on each computer and each board.
- SkellyCam makes the ID of a bridge camera from the serial number of the bridge and the channel. When a
  camera gets a different channel, its frames get the calibration of a different camera. So the bridge
  must remember the channels, and must not give them in sequence at each start.
- SkellyCam on Linux uses the serial number of a USB camera when it is the only one, and else the port.
  The bridge uses the two together, because the OV9281 camera here has the serial number `01.00.00`,
  which other cameras of the model can have too.

## Evidence

One run, 2026-12-27, on one LuckFox Aura with two CSI cameras and one USB OV9281, with
`scripts/H7MK-any-usb-port.sh`. No cable moved: the kernel switched the USB device off and on, and
a change of the port in the file stood for a move.

| Case | Result |
|---|---|
| First start | the camera got channel 2, and the empty channel had the status `Absent` |
| Start with the camera on channel 3 in the file | channel 3 |
| The same, with a different port in the file | channel 3, and the file got the new port |
| The camera appears while the bridge runs | the bridge used it on channel 2 after approximately 4 s |
| The camera goes and comes back on its port | the same channel, with no new start |

- A Windows computer then received the two CSI cameras and the USB camera for 3 s each, one after the
  other. No frame was lost.
- The unit tests in `src/usb_slots.rs` have two cameras, also with the same serial number.
- Not tested: a real move of a cable, two USB cameras at once, and a camera on Windows.

## Consequences

- A camera that is connected while an application has control appears only after the application
  releases it.
- When a camera with a serial number that is not unique moves to a new port, it can be a new camera for
  the bridge. When it is replaced by one with the same serial number, the bridge cannot tell.
- The bridge has four channels at most.

## Alternatives rejected

- **The channels in the sequence of the ports at each start.** When one camera is not there, the next
  one gets its channel.
- **Only the serial number.** Cheap cameras share serial numbers.
- **An ID of the camera in GenICam, and SkellyCam uses it.** It changes the contract with the receiver
  (section 10 of the spec). It stays possible later.
