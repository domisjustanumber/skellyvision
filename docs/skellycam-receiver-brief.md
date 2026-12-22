# SkellyCam GigE Vision receiver: brief for Phase 1

2026-12-10, Dom Scott

This brief is for a Claude Code session that works in a new fork and worktree of SkellyCam. It
stands alone. You do not need an earlier conversation. Your job is to plan, then build, the
receiving side of the USB to GigE Vision camera bridge. Plan first. Bring the plan back to Dom
before you write large amounts of code.

The full design of the bridge is in the Phase 1 spec,
[`specs/phase1-bridge.md`](../specs/phase1-bridge.md). Section 10 of the spec is the contract with
the receiver. This brief repeats each item that the receiver depends on, so the spec is background
reading. When this brief and the spec do not agree, the spec is correct. Tell Dom about the
difference.

## 1. What the bridge is

- A Linux application (Rust) that takes 1 to 4 USB UVC cameras that send MJPEG. It shows them on
  one Ethernet interface as one GigE Vision device.
- The bridge passes each frame through as JPEG, with no change. It does not decode or encode a
  frame.
- Target rates: 2× 720p120 must work. 1× 1080p120 where the camera allows it. 3 to 4 cameras are
  best effort.
- Cameras: ELP AR0234 and DECXIN AR0234 (USB 3.0), DECXIN OV9281 (USB 2.0, mono).
- The bridge runs first on a Linux laptop, then on a LuckFox Aura (Rockchip RV1126B). SkellyCam
  runs on a different PC.
- Status: the Phase 1 bridge code is in this repository. Its tests pass on recorded JPEG files. It
  is not tested on real cameras yet. The interface below is the contract between the two sides.

## 2. Your goal

Add GigE Vision camera support to SkellyCam. It must:

1. receive the JPEG streams of the bridge with accurate timing for each frame;
2. grow later into support for usual GigE Vision industrial cameras (uncompressed pixel formats)
   with no rewrite.

Phase 2 adds hardware triggers through GigE Vision action commands. Phase 3 adds H.264 streams
from CSI cameras. Neither is in scope now, but do not design them out.

## 3. The interface contract

### Device model

- One GigE Vision device on one IP address. GVCP control is on UDP port 3956.
- N stream channels (N = 1 to 4), one for each camera. Each has its own destination port.
  GevStreamChannelCount reports N.
- The features of each camera are under SourceSelector (Source0 to Source3). Source i is always
  stream channel i.
- The device memory holds the GenICam XML. Read feature names, chunk IDs and enumerations from the
  XML. Do not hardcode them. The bridge makes its XML at start-up from the attached cameras.

### Control features of the bridge

- Must have: discovery, register and memory read and write, exclusive control with heartbeat,
  packet resend (also the extended-ID form), 64-bit block IDs and the packet size test (the
  fire-test-packet and do-not-fragment bits of GevSCPSPacketSize).
- Possibly present: ForceIP, and an event channel for lost-camera and frame-drop events. Make sure
  that the receiver also works when they are not present.
- Possibly present: the PTP features, only on a device with a PTP clock. PTP is off by default, and the
  receiver can ignore it ([section 6 of the spec](../specs/phase1-bridge.md#ptp)).
- Not present in Phase 1: multicast, IP configuration over GVCP, action commands.

### GenICam features that you use

- For each source: Width, Height, AcquisitionFrameRate.
  - These accept only the combinations that the camera advertises. The bridge rejects other
    combinations with a GenICam error. Show the valid modes to the user.
- For each source, read-only:
  - ImageCompressionMode, always JPEG.
  - PixelFormat, the decoded colour format (for example YCbCr422\_8, or Mono8 for greyscale JPEG).
  - PayloadSize, a worst-case buffer size for one JPEG frame and its chunks.
- For each source: ExposureAuto (Off by default), ExposureTime in µs (100 µs steps in the camera),
  Gain, AcquisitionMode (Continuous only), AcquisitionStart, AcquisitionStop.
- Transport: GevStreamChannelSelector, GevSCPSPacketSize (default 1500, up to 9000), GevSCPD,
  GevSCPHostPort, GevSCDA, GevHeartbeatTimeout.
- Time:
  - GevTimestampTickFrequency, which is 1,000,000,000 (1 tick = 1 ns).
  - TimestampLatch, TimestampLatchValue and TimestampReset. The bridge also publishes the older
    names GevTimestampControlLatch and GevTimestampValue.
- Throughput: DeviceLinkThroughputLimit (default 900 Mbit/s, for all streams together).
- Chunks: ChunkModeActive, ChunkSelector, ChunkEnable, ChunkTimestamp, ChunkExposureTime,
  ChunkGain, and the custom ChunkBridgeTimestampSource.
- Bridge statistics for each source (custom, read-only): measured bitrate, frames captured, frames
  sent, frames dropped at the bridge, timestamp fallbacks. The names come from the XML.

### Stream format (GVSP)

- Payload type JPEG (0x0006) with extended chunk mode, so 0x4006 on the wire.
- The JPEG leader holds:
  - a 64-bit timestamp in device ticks, at the start of exposure;
  - the payload data size (64-bit);
  - the timestamp tick frequency (64-bit);
  - the data format (32-bit).
- Data packets hold the JPEG bytes, then the chunk data. The trailer is generic.
- Block IDs are 64-bit (extended IDs). They follow the capture sequence of the camera. A gap in
  the block IDs is a dropped frame: at the bridge, which counts it, or on the network.
- The bridge never sends a partial frame. When its 2-frame queue for a stream is full, it drops
  whole frames, oldest first.
- The bridge paces the packets. It sends each frame over approximately 70% of the frame interval,
  not in one burst.

### Chunk data for each frame

- ChunkTimestamp: start of exposure, in device ticks. It has the same value as the leader
  timestamp.
- ChunkExposureTime: exposure in µs.
- ChunkGain.
- ChunkBridgeTimestampSource:
  - 0 = recovered from the clock of the camera (best);
  - 1 = first-packet fallback (less accurate);
  - 2 = auto exposure is on, so the exposure value is the last commanded value.
- An optional debug chunk with raw UVC clock values. It is off by default. Ignore it unless Dom
  asks for it.

## 4. What to build

### 4.1 GVSP JPEG reception: the viva-genicam fork

Agreed route ([ADR-DVG3](../decisions/entries/DVG3-viva-genicam-receiver-and-no-aravis.md)):
receive with viva-genicam (Rust, MIT, with Python wheels). Put the fixes in a fork of
viva-genicam under the account of Dom. Offer them to the author of viva-genicam after the tests
pass, and only with the approval of Dom. This replaces the Aravis patch of the first brief.

The released viva-genicam (0.13.1, verify) finds the bridge, reads its XML and reads and writes
its features. It does not assemble JPEG frames. The fork must:

1. Parse the JPEG leader (0x0006, with or without the 0x4000 extended-chunk flag). Use its payload
   data size to set the frame size and the number of expected packets. Keep the device timestamp of
   the leader.
2. Give the JPEG bytes and the chunk data to the caller, with the payload type.
3. Accept H.264 (0x0008) in the same way if the cost is small now, because Phase 3 needs it.
4. Keep packet resend and extended IDs working for these payloads.
5. Let the Python API open a stream on a selected stream channel.
6. Add tests for each item above.

The bridge tests use the same code: `tests/viva_genicam.rs` in this repository uses the fork at
a fixed commit. When the fork changes, tell Dom the new commit, so that the bridge test can move to
it.

### 4.2 GigE Vision camera backend in SkellyCam

Fit this into the camera architecture of SkellyCam in the best way. Your plan decides how. The
backend must:

1. Discover GigE Vision devices on the selected interface. Show each source as a different camera
   in SkellyCam.
2. Take control of the device and keep the heartbeat. Release control correctly at exit.
3. Configure each source:
   - select from the valid modes;
   - set exposure and gain;
   - set ChunkModeActive and enable the four chunks.
4. Run the packet size test for each stream. Then open one stream for each source, with sufficient
   buffers for 120 fps.
5. Read the JPEG bytes and the chunks of each frame. Decode with the existing JPEG decode path of
   SkellyCam, or with a faster path if 120 fps needs it.
6. Convert the timestamps to the host clock (4.3). Attach these to each frame:
   - start of exposure;
   - mid-exposure (start + exposure / 2);
   - the timestamp source flag.
7. Monitor block ID gaps for each camera and report dropped frames.
8. Show statistics for each camera: fps, bitrate, drops, and the percentage of frames for each
   timestamp source. Also read the statistics features of the bridge.
9. When a camera is lost, keep the other streams running. Connect it again when the bridge reports
   it back.

### 4.3 Clock sync by timestamp latch ping-pong

All bridge timestamps are in the clock of the bridge. SkellyCam maps them to its host clock with
the standard GigE Vision timestamp latch. No PTP master or other daemon is necessary.

1. Record the host time t0 (a monotonic clock with ns resolution). Write the latch. Record the host
   time t1 when the device acknowledges the write.
2. Read the latched value (64-bit device ticks; convert with GevTimestampTickFrequency).
3. Pair the device value with (t0 + t1) / 2. Keep the round-trip time t1 − t0.
4. Take bursts of samples (for example 20, some ms apart) every few seconds. In each window, keep
   the samples with the lowest round trip and discard the others.
5. Fit host\_time = a + b × device\_time by linear regression over a rolling window of the kept
   samples. The fit gives the offset and the drift.
6. Convert each frame timestamp with the current fit. Show the fit residuals and the round-trip
   statistics, so that the user can see the sync quality.
7. Use the host clock that SkellyCam already uses for its other cameras, so that GigE and USB
   cameras are on one timeline.

The bridge latches its clock with the kernel receive time of the latch write. This keeps the
jitter on its side low. The expected accuracy is tens of microseconds. This is an estimate that
tests must confirm.

## 5. Tests before you use the real cameras

Options to examine in your plan:

- The replay source of the bridge. It sends recorded JPEG files over GVSP with the leader, chunks
  and pacing of this contract. To use it, set `replay` in place of `usb_port` in a camera block of
  the config. [`examples/bridge.toml`](../examples/bridge.toml) shows how.
- The simulated GigE device of viva-genicam, extended to send JPEG payloads with chunks. This is
  also the test in 4.1.

Then test with the bridge and real cameras on two machines: the bridge on a Linux laptop, SkellyCam
on a different PC.

## 6. Acceptance tests for the receiver

1. 2× 720p120 from the bridge for 10 minutes. No frames are lost at the receiver on a clean link,
   and the block IDs have no gaps.
2. 1× 1080p120 for 10 minutes.
3. The packet size test selects 9000 bytes when the path accepts jumbo frames, and 1500 when it
   does not.
4. Packet resend recovers packets that a test drops (use tc netem on the bridge side to drop
   packets).
5. Clock sync: the fit residuals and the offset are stable over 10 minutes. Report the numbers.
6. Timestamps: the mid-exposure times of two cameras that record the same LED flash agree within
   the expected error. Dom has an LED test tool planned on the bridge side.
7. When you disconnect one camera at the bridge, the other streams continue in SkellyCam. When you
   connect it again, its stream starts again.
8. The fork still receives a usual image-payload GigE Vision camera, or the simulated device in
   image mode, after the JPEG fix.

## 7. What to bring back to Dom

A plan that tells:

- where the GigE Vision backend is in SkellyCam;
- the scope of the viva-genicam fork, and how SkellyCam users on each system get it;
- the test setup that you use before you have real cameras;
- the order of the work;
- each item in this contract that does not agree with the needs of SkellyCam.

Tell Dom about a contract change before you build around it, because the bridge uses the same
contract.
