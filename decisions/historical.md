# Decision log: historical entries

<!-- kit:historical-intro -->
These entries are `rejected`, `superseded by XXXX`, `absorbed into <path>#<anchor>`,
`evidence; used by XXXX`, `evidence; replaced by XXXX` or `done`. They are not in the read path. Read an entry here only to find
the reason for a decision. The [index](README.md) has the Active and Proposed entries and the
[Rules](README.md#rules).
<!-- /kit -->

### Historical

| # | Decision | Status |
|---|----------|--------|
| [42AY](entries/42AY-jpeg-payload-passthrough-and-aravis-patch.md) | GVSP JPEG payload, passed through with no decode; the receiver patches Aravis for JPEG | absorbed into [`specs/phase1-bridge.md#1-goal-and-scope`](../specs/phase1-bridge.md#1-goal-and-scope), [`specs/phase1-bridge.md#gvsp-stream-channels`](../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam) |
| [T90Z](entries/T90Z-rust-on-a-viva-genicam-fork-mit.md) | Rust on a fork of the viva-genicam simulated GigE device; MIT; a new repository under the account of the user | absorbed into [`specs/phase1-bridge.md#3-architecture`](../specs/phase1-bridge.md#3-architecture) |
| [M5YF](entries/M5YF-one-device-one-stream-channel-per-camera.md) | One GigE Vision device on one IP, with one stream channel for each camera under SourceSelector | absorbed into [`specs/phase1-bridge.md#4-gige-vision-device-model`](../specs/phase1-bridge.md#4-gige-vision-device-model) |
| [X2QE](entries/X2QE-phase-1-protocol-and-feature-set.md) | Phase 1 scope, the GVCP commands and the GenICam features; registers kept free for Phase 2 actions | absorbed into [`specs/phase1-bridge.md#1-goal-and-scope`](../specs/phase1-bridge.md#1-goal-and-scope), [`specs/phase1-bridge.md#gvcp-control-channel`](../specs/phase1-bridge.md#gvcp-control-channel), [`specs/phase1-bridge.md#7-genicam-features-xml`](../specs/phase1-bridge.md#7-genicam-features-xml), [`specs/phase1-bridge.md#13-hooks-for-later-phases`](../specs/phase1-bridge.md#13-hooks-for-later-phases) |
| [B2R9](entries/B2R9-start-of-exposure-timestamps-from-uvc-clock.md) | Start-of-exposure timestamps from userspace UVC PTS and SCR recovery, a first-packet fallback, a per-model offset and an LED test tool | absorbed into [`specs/phase1-bridge.md#what-the-timestamp-means`](../specs/phase1-bridge.md#what-the-timestamp-means), [`specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc`](../specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc), [`specs/phase1-bridge.md#led-test-tool-in-phase-1`](../specs/phase1-bridge.md#led-test-tool-in-phase-1) |
| [QG77](entries/QG77-host-sync-by-timestamp-latch-ping-pong.md) | The receiver syncs to the bridge clock by timestamp latch ping-pong; no IEEE 1588 in Phase 1 | absorbed into [`specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock`](../specs/phase1-bridge.md#syncing-the-host-to-the-bridge-clock) |
| [DY92](entries/DY92-pacing-packet-size-and-throughput-limit.md) | Pacing by fq and SO_MAX_PACING_RATE over 70% of the frame interval; 1500-byte packets by default, up to 9000; a 900 Mbit/s throughput limit | absorbed into [`specs/phase1-bridge.md#gvsp-stream-channels`](../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#8-network-and-pacing`](../specs/phase1-bridge.md#8-network-and-pacing) |
| [71PW](entries/71PW-whole-frame-drops-and-per-frame-chunks.md) | Whole frames drop from a 2-frame queue, oldest first; block IDs follow capture order; each frame carries timestamp, exposure, gain and a timestamp-source chunk | absorbed into [`specs/phase1-bridge.md#gvsp-stream-channels`](../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#7-genicam-features-xml`](../specs/phase1-bridge.md#7-genicam-features-xml), [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug) |
| [PMR0](entries/PMR0-camera-mapping-by-usb-port-and-hot-plug.md) | Cameras map to stream channels by USB port path; a small config file; an unplugged camera stops only its own channel | absorbed into [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug) |
