# 7CBK — CSI frames are all-intra 4:2:0 H.264 with flat chroma, on MPP

**Status:** accepted, 2026-12-15 and 2026-12-16 (user, CSI planning task, Q3 to Q5, Q11, Q13,
Q14, Q14b and Q20, and two later messages). Absorbed into
[`specs/phase2-csi.md#1-goal-and-scope`](../../specs/phase2-csi.md#1-goal-and-scope),
[`specs/phase2-csi.md#3-capture-path`](../../specs/phase2-csi.md#3-capture-path),
[`specs/phase2-csi.md#4-encoding`](../../specs/phase2-csi.md#4-encoding),
[`specs/phase2-csi.md#6-genicam-features`](../../specs/phase2-csi.md#6-genicam-features),
[`specs/phase2-csi.md#9-tests-and-the-timing-rig`](../../specs/phase2-csi.md#9-tests-and-the-timing-rig),
[`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam),
2026-12-27 (no PR yet).

## Decision

1. The bridge encodes the frames of a CSI camera to H.264 High profile, 4:2:0, with flat chroma
   planes (U = 128, V = 128). It does not encode 4:0:0. USB cameras stay MJPEG with no decode, and
   the bridge does not encode JPEG now.
2. Each access unit is SPS, PPS and one IDR picture. GOP length is a GenICam feature, default 1.
   The rate control is VBR with a QP range and a highest bitrate: the lower of 200 Mbit/s and the
   share of the stream of the throughput limit.
3. VICAP writes 8-bit luma into the luma plane of NV12-sized DMA buffers whose chroma the bridge
   filled with 128 once. The encoder reads the buffers with no copy. MPP is the encoder, through
   thin bindings of the bridge, loaded at run time. No GStreamer and no rockit.
4. An encoder interface has two back ends: MPP (feature `rockchip`), and x264 through the
   `ffmpeg` program (feature `test-x264`) for tests. x264 matches the MPP settings as closely as
   it can. It is never in a release build. A Y8 replay source runs the encode path on any system.
5. GVSP sends the access unit with the H.264 payload type and the same chunks as a JPEG frame.
   The receiver takes the timestamp from `ChunkTimestamp`. H.264 assembly goes in the
   viva-genicam fork. Section 10 of the Phase 1 spec adds the H.264 requirements.
6. GenICam: `ImageCompressionMode` `H264`, and the features `BridgeEncoderGopLength`,
   `BridgeEncoderQpMin`, `BridgeEncoderQpMax` and `BridgeEncoderMaxBitrate` for each source.

## Reason

- A standard 4:2:0 stream decodes on each decoder, hardware decoders too. The flat chroma costs
  few bits. This replaces the 4:0:0 choice of the first round (user, 2026-12-16).
- Each frame decodes alone, so a lost frame costs one frame, and the receiver can start on any
  frame.
- The pre-filled chroma keeps the capture path free of copies.
- The test encoder must match the Aura encoder as closely as possible (user, 2026-12-16). x264 can
  make High profile 4:2:0 with CABAC and the 8x8 transform. OpenH264 makes Constrained Baseline
  only.
- `ffmpeg` as a separate program keeps GPL code out of the bridge.

## Evidence

- Code fact: the loopback test `tests/loopback_h264.rs` sends a Y8 replay through x264 and
  GVSP, decodes each access unit with `ffmpeg`, and finds chroma within 1 of 128 and a mean luma
  error below 3.

## Alternatives rejected

- **4:0:0 H.264.** Some decoders, hardware decoders above all, do not take it.
- **OpenH264 as the test encoder.** Baseline profile only, so it cannot match the Aura encoder.
- **GStreamer or rockit.** More layers, and no control of the buffers.
