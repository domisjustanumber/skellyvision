# X2QE — Phase 1 scope, GVCP feature set and GenICam feature set

**Status:** accepted, 2026-12-10 (user, Phase 1 review round one, Q4, Q5 and Q12, with Q6 and Q16). Absorbed into [`specs/phase1-bridge.md#1-goal-and-scope`](../../specs/phase1-bridge.md#1-goal-and-scope), [`specs/phase1-bridge.md#gvcp-control-channel`](../../specs/phase1-bridge.md#gvcp-control-channel), [`specs/phase1-bridge.md#7-genicam-features-xml`](../../specs/phase1-bridge.md#7-genicam-features-xml), [`specs/phase1-bridge.md#13-hooks-for-later-phases`](../../specs/phase1-bridge.md#13-hooks-for-later-phases), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. **Out of scope for Phase 1.** GigE Vision certification, IEEE 1588 features, multicast, IP
   configuration over GVCP, decode or transcode of frames, CSI cameras and H.264, and hardware
   triggers and action commands. The OS sets the IP address, and the bootstrap registers report it.
2. **GVCP, must have.** Discovery, register read and write, memory read and write, control channel
   privilege with heartbeat, packet resend with the extended-ID form, 64-bit block IDs, and the
   fire-test-packet and do-not-fragment bits of each stream channel. The capability register gives
   each of them.
3. **GVCP, nice to have.** ForceIP and an event channel.
4. **GVCP, later.** Action commands and scheduled actions in Phase 2. Keep the action device key and
   the group key and mask registers free in the register map now.
5. **GenICam, must have.** The features that section 7 of the spec lists as must have. This includes
   `ChunkTimestamp` and `ChunkExposureTime`, which moved up from nice to have, because the receiver
   needs the exposure of each frame ([ADR-B2R9](B2R9-start-of-exposure-timestamps-from-uvc-clock.md)).
6. **GenICam, nice to have.** Other UVC controls under their SFNC names, JPEG quality where the camera
   gives a control for it, and a debug chunk with the raw UVC clock values.

## Reason

- Phase 1 must stream JPEG frames with good timestamps to one receiver. Each feature in scope serves
  that goal or the packet size test that a receiver runs at start-up.
- Phase 2 triggers use action commands. Free registers now stop a later change of the register map.

## Alternatives rejected

- **Command concatenation, PENDING_ACK, more than one message channel and multicast.** Phase 1 has no
  need for them.
