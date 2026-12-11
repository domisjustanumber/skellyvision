# PMR0 — Camera-to-channel mapping by USB port path, a small config file, and hot-plug per channel

**Status:** accepted, 2026-12-10 (user, Phase 1 review round two, Q17 and Q18). Absorbed into [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge maps a camera to a stream channel by its USB port path. It uses the serial number only
   where the serial number is unique.
2. A small config file holds the camera-to-channel mapping, the network interface, the default video
   mode, exposure and gain of each channel, and the device name strings.
3. GenICam sets all other values live.
4. When a camera disappears during streaming, only its channel stops. When the event channel is
   present, the bridge sends a lost-camera event. The other channels continue.
5. When a camera comes back on the same port, the bridge opens it again on the same channel with its
   last settings.
6. A different camera model on that port is an error until a restart, because the bridge makes the
   mode list of the XML at start-up.

## Reason

- Cheap cameras often have the same serial number, so a serial number alone cannot identify a camera.
  The USB port path is stable while the cables stay in place.
- A camera that drops off the bus must not stop the other cameras of a capture.

## Not repeated

- Do not identify a camera only by its serial number. Cheap cameras share serial numbers.
