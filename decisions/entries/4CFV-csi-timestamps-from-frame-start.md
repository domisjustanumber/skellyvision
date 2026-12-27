# 4CFV — CSI timestamps from the frame start of VICAP

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q12). Absorbed into
[`specs/phase2-csi.md#5-timestamps`](../../specs/phase2-csi.md#5-timestamps),
[`specs/phase2-csi.md#7-config`](../../specs/phase2-csi.md#7-config),
2026-12-27 (no PR yet).

## Decision

1. Start of exposure = the frame-start time of VICAP, converted from CLOCK\_BOOTTIME to
   CLOCK\_MONOTONIC, minus the exposure, plus the per-model offset that the timing rig measures.
2. The config key `csi_clock` gives the clock of VICAP: `boottime` (default) or `monotonic`.
3. The frames have the timestamp source 3, "CSI frame start".
4. Phase 3 replaces the frame-start time with the time of the trigger of each frame.

## Reason

- VICAP stamps each buffer at the frame-start interrupt, which comes after the exposure of a
  global-shutter sensor (verify).
- The bridge clock is CLOCK\_MONOTONIC (Phase 1), so the time of a suspend must come out.

## Not repeated

- The kernel timestamp of a V4L2 buffer is not always CLOCK\_MONOTONIC, whatever its flags say.
  Check the clock of each driver.
