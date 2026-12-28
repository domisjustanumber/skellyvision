# 4W2G — A new Aura streams with a default config, and takes a USB camera on any port

**Status:** accepted, 2026-12-27 (user). It is not absorbed: no normative document covers the image of the Aura.

## Decision

1. The image has a default config, `/usr/share/gige-bridge/default.toml`. `S60gige-bridge` uses it when
   `/userdata/bridge.toml` is not there. This replaces rule 3 of
   [ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md).
2. The two CSI connectors have fixed channels: `CSI0` is 0 and `CSI1` is 1. Channels 2 and 3 take a USB
   camera on any port ([ADR-H7MK](H7MK-a-usb-camera-on-any-port.md)). A channel with no camera has the
   status `Absent`.
3. The default config sets 1280x800 at 120 fps for the CSI cameras. It sets no mode for the USB cameras:
   the bridge takes one from the camera. The receiver sets all else over GenICam.
4. The device writes only the channels of the USB cameras, to `/userdata/usb-cameras.json`. It writes
   nothing to `/userdata/bridge.toml`. That file stays for a person who wants a
   different config, and it replaces the default config as a whole.
5. The default config is for the OV9281 on CSI. Other CSI sensors wait for
   [the Phase 2 spec](../../specs/phase2-csi.md).

## Reason

- The user decided that no USB port is fixed in a config file: a camera must work on any port.
- A camera keeps its channel, so it keeps its calibration after a restart, and when a different camera
  is disconnected.
- [ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md) rejected a default config because the
  bridge stopped again and again without its cameras. Since
  [ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md) it starts with the cameras that are there.
- A default config in the image changes with an update of the image. A file that the device writes at its
  first start does not.
- The device makes its own serial number from its MAC address, and it takes a link-local address when the
  network gives none. So two new devices need no settings to be different.
- The first CSI mode is 144 fps. Two cameras at that rate need 295 Mpx/s, which is more than the budget of
  [ADR-VYB4](VYB4-the-encoder-budget-of-the-aura.md). At 120 fps they need 246 Mpx/s.

## Evidence

- One run, 2026-12-27, on one LuckFox Aura with two OV9281 over CSI and one USB OV9281, received on a
  Windows computer with viva-genicam. The config had no mode and no `[device]` table, and it named two USB
  ports. Each channel streamed alone for 3 s: channels 0 and 1 gave 423 complete frames each at 144 fps,
  and the USB camera gave 338 at 120 fps. No frame was lost. The empty USB port had the status `Absent`.
- The same with channels that take any USB camera is in [ADR-H7MK](H7MK-a-usb-camera-on-any-port.md).
- One run, 2026-12-27, on the same board: the new `S60gige-bridge` with no config file of the user started
  the bridge with `default.toml`. A Windows computer received each channel for 3 s: 353, 353 and 338
  complete frames on channels 0, 1 and 2, and none lost. Channel 3 had the status `Absent`. The script and
  the config were in `/tmp`, so an image with them was not started.
- With one CSI node and two USB ports that do not exist, the bridge started with 1 of 4 cameras.
- The SkellyCam receiver leaves out a source with the status `Absent` (`read_sources` in
  `skellycam/core/camera/capture/gige/broker.py`, branch `dom/gige-h264`).

## Consequences

- A receiver sees four channels also when one camera is connected. It must read `BridgeCameraStatus`.
- The device has four channels at most, and the CSI connectors keep two of them. So a third USB camera
  needs a config file, also when no CSI camera is there.
- A CSI camera that is connected while the board is on appears only after a restart.

## Alternatives rejected

- **A fixed channel for each USB connector.** A user then must know which connector to use, and a hub
  does not work.
- **The device finds the cameras at its first start and writes the config.** A camera that is connected
  later then needs a login, or a reset of the file.
- **The bridge finds the cameras at each start and gives the numbers in sequence.** The number of a camera
  then changes when a different camera is missing, and its frames get the wrong calibration.
- **Settings over the network, for example a web page.** It is more to build and to keep safe, and
  a receiver can already set the camera over GenICam.

## Open work

See [open-work.md](../open-work.md).
