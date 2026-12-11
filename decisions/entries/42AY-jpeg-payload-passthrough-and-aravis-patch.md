# 42AY — GVSP JPEG payload, passed through, with a JPEG patch for the Aravis receiver

**Status:** accepted, 2026-12-10 (user, Phase 1 review round one, Q1). Absorbed into [`specs/phase1-bridge.md#1-goal-and-scope`](../../specs/phase1-bridge.md#1-goal-and-scope), [`specs/phase1-bridge.md#gvsp-stream-channels`](../../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge sends each MJPEG frame of a camera as one GVSP block with the payload type JPEG
   (0x0006). Extended chunk mode is on, so the payload type on the wire is 0x4006 (verify).
2. The bridge does not decode, transcode or encode a frame. The JPEG bytes go out as the camera sent
   them.
3. The receiver side patches the GVSP receiver of Aravis to accept the JPEG payload type. The patch
   keeps the device timestamp of the leader and gives the JPEG bytes and the chunk data to the
   application. The patch also covers H.264 (0x0008) when that costs little.
4. The patch is offered to the Aravis project upstream, under its licence (LGPL).
5. A GVSP receiver of its own in SkellyCam is the fallback, only when the patch stalls.

## Reason

- JPEG (0x0006) is the payload type that the GigE Vision standard gives for JPEG data. A standard
  payload works with other tools, for example the Wireshark GVSP dissector.
- Stock Aravis rejects a JPEG leader with `ARV_BUFFER_STATUS_PAYLOAD_NOT_SUPPORTED`, and it replaces
  the device timestamp with host time (spec section 10, verify). So a receiver change is necessary in
  each case.
- No decode keeps the CPU load low on the small boards of the later targets, and keeps the image
  quality of the camera.
- H.264 in Phase 3 has the same gap in Aravis. One patch can cover both payload types.

## Consequences

- SkellyCam needs a patched Aravis until the patch is upstream. Packaging for Windows and macOS is a
  risk that the receiver plan must check.

## Alternatives rejected

- **Each JPEG frame as one part of a GEV 2.1 multipart payload.** Stock Aravis accepts multipart, but
  almost no devices use multipart in this way.
- **JPEG bytes in the normal image payload type.** This is not standard, and it confuses other tools.
