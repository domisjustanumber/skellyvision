# X947 — Measure the encoder budget first; CSI modes and crops

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q9, Q19 and Q22). Absorbed into
[`specs/phase2-csi.md#6-genicam-features`](../../specs/phase2-csi.md#6-genicam-features),
[`specs/phase2-csi.md#8-modes-and-the-encoder-budget`](../../specs/phase2-csi.md#8-modes-and-the-encoder-budget),
[`specs/phase2-csi.md#11-build-steps`](../../specs/phase2-csi.md#11-build-steps),
2026-12-27 (no PR yet).

## Decision

1. Build step 2a measures the budget of the encoder in Mpx/s for 4:2:0 all-intra at each mode,
   with one and two streams. The bridge then refuses a frame rate that would take the streams
   over the budget. Nothing goes below 1280x720 at 30 fps.
2. Modes: the full sensor size, plus centred 1920x1080 and 1280x720 crops where the sensor allows
   them. Frame rates from 30 fps up to the limit of the sensor. `OffsetX` and `OffsetY` change
   only while the source does not acquire.
3. The build steps are 1, 2a (encoder budget), 2b (timestamp offset), 3, 4 and 5, one pull request
   each, in that order.

## Reason

- The rating of the RV1126B encoder (4K30, about 249 Mpx/s) is a datasheet number. The real
  budget for all-intra can be lower.
- A refused rate is visible to the user; a dropped frame is not until it happens.
