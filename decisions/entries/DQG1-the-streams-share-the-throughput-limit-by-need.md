# DQG1 — The streams share the throughput limit by need

**Status:** accepted, 2026-12-28 (user, in words: "Yes, change it", to the question if each Aura must split
its limit by what each camera needs). Absorbed into
[`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing),
[`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml) and
[`specs/phase2-csi.md#4-encoding`](../../specs/phase2-csi.md#4-encoding), 2026-12-28 (at landing).

## Decision

1. The bridge splits `DeviceLinkThroughputLimit` between the active streams by the rate that each stream
   needs. The need is the pacing rate without a limit: a high percentile of the recent frame sizes, divided by
   0.7 of the frame interval.
2. When the needs do not fit, but the frames fit in their intervals, each part goes down by the same factor.
   When the frames do not fit, the largest streams get less than they need.
3. The sum of the send rates of all streams is never above the limit, also while a stream starts or its
   frames become larger. A stream takes a rate for each frame, only from what the other streams do not
   use at that moment. The bursts of 100 µs of the token bucket and the resent packets are not in this sum.
4. A stream that starts has no need until its first frame. The bridge knows the size of the frame before
   it sends it, so it does not guess.
5. The highest bitrate of an H.264 encoder stays at an equal part of the limit for each present camera.
6. The read-only feature `BridgeThroughputSplitByNeed` is 1. A receiver uses it to know the split.

## Reason

- An Aura sends about 117 Mbit/s from its USB camera and 26 and 27 Mbit/s from its two CSI cameras. With an
  equal split, a limit of 300 Mbit/s gives each stream 100. The USB camera loses frames, and most of the limit
  is not used.
- SkellyCam gives each device a part of the network port with this limit. With the equal split, a
  port of 1 Gbit/s is enough for two such devices. By calculation, the split by need is enough for four.
- An encoder keeps its highest bitrate while it runs, and the other streams can start later. With
  equal parts, the H.264 streams alone always fit in the limit.

## Consequences

- When the frames do not fit, a new stream with large frames can take rate from a running stream only when
  the running stream also has large frames. A receiver must keep the sum of the measured bitrates under
  the limit.
- A lower limit applies from the next frame of each stream, not in the middle of a frame.
- The encoder does not see a change of the limit until the next start of its stream.

## Evidence

- `the_streams_together_never_send_above_the_limit` in `src/gev/regs/device.rs`: 100,000 random starts and
  ends of frames of four streams, with needs and limits that jump. The sum was never above the limit.
- `a_stream_with_large_frames_loses_none_next_to_small_streams` in `src/gev/sender.rs`: three streams with
  the rates of the Aura divided by 10, on loopback, 120 frames each. In a Linux container on a PC, 58 of 60 runs
  lost no frame and 2 runs lost one. With an equal split, each of 5 runs lost 16.
- There is no measurement on an Aura yet.

## Alternatives rejected

- **Equal parts, and what a small stream does not use for the others.** It is the same when all needs fit.
  When they do not fit, a large stream loses frames while small streams still have a margin.
- **A first part from the video mode, for a stream that starts.** The size of a JPEG frame depends on the
  scene, and the first frame gives it.
- **Refuse a stream that does not fit.** The need is not known when a receiver starts the stream.

## Open work

See [open-work.md](../open-work.md).
