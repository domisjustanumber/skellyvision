# 12FC — GVCP listens on UDP port 3956, not 3762

**Status:** accepted, 2026-12-11 (user, after the Phase 1 build found the error). Absorbed into [`specs/phase1-bridge.md#4-gige-vision-device-model`](../../specs/phase1-bridge.md#4-gige-vision-device-model), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. The bridge answers GVCP on UDP port 3956 by default. The config key `gvcp_port` can change it.
2. Section 4 of [`specs/phase1-bridge.md`](../../specs/phase1-bridge.md#4-gige-vision-device-model)
   changes from "UDP port 3762" to "UDP port 3956".

## Reason

- 3956 is the GVCP port that IANA gives to GigE Vision (verify), and the port that the GigE Vision
  standard uses for discovery and control (verify).
- Aravis sends discovery and control to port 3956. The constant is `ARV_GVCP_PORT` in
  `src/arvgvcpprivate.h` of Aravis.
- A receiver does not find a device on port 3762, so the text of the spec is an error.

## Evidence

- Code fact: `GVCP_PORT` in `src/gev/consts.rs` is 3956. The loopback test and the Aravis test on
  the replay source use it. Stock `arv-tool-0.10` reads each feature of the bridge on that port.

## Alternatives rejected

- **Port 3762.** No GigE Vision receiver uses it.
