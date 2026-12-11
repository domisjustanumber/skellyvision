# M5YF — One GigE Vision device with one stream channel for each camera

**Status:** accepted, 2026-12-10 (user, Phase 1 review round one, Q3). Absorbed into [`specs/phase1-bridge.md#4-gige-vision-device-model`](../../specs/phase1-bridge.md#4-gige-vision-device-model), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge is one GigE Vision device on one IP address. It answers GVCP on UDP port 3956 ([12FC](12FC-gvcp-port-3956.md)).
2. The bridge has N stream channels, one for each camera (N = 1 to 4). Each channel streams to its own
   destination port. `GevStreamChannelCount` gives N.
3. The features of each camera are under the SFNC `SourceSelector` (`Source0` to `Source3`). Source i
   is always stream channel i.
4. The bridge makes the GenICam XML at start-up from the cameras that it finds and the config file. It
   serves the XML from device memory through the bootstrap XML URL (`local:...`).

## Reason

- One device gives one control session, one heartbeat and one device clock for all cameras. The
  receiver syncs one clock for the full rig.
- Aravis selects a stream channel through `GevStreamChannelSelector` since 0.8.0, so a receiver opens
  one stream for each channel (spec section 4, verify).

## Alternatives rejected

- **One virtual IP and one device for each camera.** It needs one IP address, one control session and
  one clock sync for each camera.
- **One multipart block that holds a frame of each camera.** The cameras then share one block, so a
  late frame of one camera holds the frames of the other cameras.
