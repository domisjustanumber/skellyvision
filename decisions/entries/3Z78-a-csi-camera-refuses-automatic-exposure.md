# 3Z78 — The bridge refuses automatic exposure for a CSI camera

**Status:** accepted, 2027-01-01 (user; the agent proposed it after two dark recordings of the user). Absorbed into
[`specs/phase1-bridge.md#6-timing`](../../specs/phase1-bridge.md#6-timing), 2027-01-01 (at landing).

## Decision

1. A write of `Continuous` to `ExposureAuto` of a source that encodes gives `INVALID_PARAMETER`. Such a source is a
   CSI camera or a Y8 replay. `Off` stays good.
2. The bridge ignores `exposure_auto = true` in the config of such a source. It logs a warning.
3. A USB camera does not change.

## Reason

The drivers of the CSI cameras have no automatic exposure. Before this rule, the bridge took the write, and its
register then gave `Continuous`. The exposure and the image did not change. A receiver recorded the camera as
automatic, and the user got dark images with no warning.

## Consequences

- A receiver that sets `Continuous` with no check gets an error. SkellyCam uses its own exposure search when the
  register does not give `Continuous`.
- The XML still has the entry `Continuous` for each source, because the sources share one feature.

## Evidence

One LuckFox Aura with the image of `0105239`, 2027-01-01, one OV9281 on CSI at 120 fps, exposure 1 ms, gain 16. The mean
of the image was 25 of 255 with `Off` and 25 with `Continuous`. With 7.8 ms and gain 128 it was 251. One run.

With this rule, on the same board with two OV9281 on CSI and one on USB: the two CSI sources refused `Continuous` and read
`Off`, and the USB source took it. One run.

## Alternatives rejected

- An automatic exposure in the bridge. The receiver has an exposure search, and motion capture needs a known exposure.
