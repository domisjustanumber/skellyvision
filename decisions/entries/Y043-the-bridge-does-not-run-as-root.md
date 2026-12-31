# Y043 — On the Aura, the bridge runs as its own user, not as root

**Status:** accepted, 2026-12-30 (user: the camera program must not have full admin rights. The details are of the
implementation).

## Decision

1. `S60gige-bridge` starts the bridge as the user `gige-bridge`, with no capabilities and with `no_new_privs`.
2. The user is in the group `video`. A udev rule gives it the memory for camera pictures, the encoder and the PTP
   clock.
3. The bridge can write only in `/userdata/gige-bridge`. The file with the channels of the USB cameras is there.
4. At each start, the script gives the group `gige-bridge` the right to read `/userdata/bridge.toml`.
5. The user has the fixed ID 990, because `/userdata` stays when a new image comes.
6. The update service stays as root, because it writes the system slots.

## Reason

- GigE Vision has no login, so each computer on the network can send commands to the bridge. A fault in the bridge
  must not give control of the board.

## Evidence

Measured on 2026-12-30 on a LuckFox Aura with the image `0.1.0+g8f78fe8`. The bridge ran as user 990 in the group 28,
with an empty set of effective capabilities. An OV9281 (120 fps) and an IMX219 (30 fps) over CSI, and a USB camera
(120 fps), streamed for 20 s to `4NGP-stream-receive.py`: 5403 frames, no lost frame. One run.

The image `0.1.0+g1c0575f` gave the same result on the same day, also after a restart: user 990, empty effective and
bounding sets, and `NoNewPrivs` 1. The three cameras then streamed for 1 hour with no frame dropped by the Aura
([ADR-A1P4](A1P4-the-aura-image-has-its-own-kernel-source.md)). The image before it did not start the bridge: the
`setpriv` of BusyBox hid the one of util-linux. The build now stops when the image has that file.

## Consequences

- A config with `usb_memory = "/userdata/usb-cameras.json"` still works, but the bridge cannot write the file. Change
  the path to `/userdata/gige-bridge/usb-cameras.json`.
