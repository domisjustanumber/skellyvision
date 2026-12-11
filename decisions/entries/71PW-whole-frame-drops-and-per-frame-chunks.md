# 71PW — Whole-frame drops from a 2-frame queue, capture-order block IDs and per-frame chunk data

**Status:** accepted, 2026-12-10 (user, Phase 1 review round two, Q15 and Q16). Absorbed into [`specs/phase1-bridge.md#gvsp-stream-channels`](../../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml), [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge never sends a partial frame.
2. Each stream has a send queue of 2 frames. When the queue is full, the bridge drops the oldest frame
   and counts the drop.
3. The block ID is the capture sequence number of the camera. Each drop, at the bridge or on the
   network, is a gap in the block IDs at the receiver.
4. Each frame carries chunk data: `ChunkTimestamp`, `ChunkExposureTime`, `ChunkGain` and the custom
   `ChunkBridgeTimestampSource`.
5. `ChunkBridgeTimestampSource` is 0 for a timestamp recovered from the camera clock, 1 for the
   first-packet fallback, and 2 for auto exposure, where the exposure is the last commanded value.
6. A debug chunk with the raw UVC PTS and SCR is available. It is off by default.
7. The bridge statistics of each source are readable: measured bitrate, frames captured, frames sent,
   frames dropped at the bridge and timestamp fallbacks.

## Reason

- A partial frame is a broken JPEG. A whole-frame drop keeps each delivered frame usable.
- A short queue keeps the latency low. The newest frame is the most useful one for motion capture.
- With capture-order block IDs and a drop counter, the receiver and the user can find where a frame
  was lost.
- GigE Vision has no standard field that tells how a timestamp was made. The receiver needs it to
  weight or reject a frame, so the bridge adds a custom chunk.
