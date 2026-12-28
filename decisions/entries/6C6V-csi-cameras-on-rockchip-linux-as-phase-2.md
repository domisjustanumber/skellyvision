# 6C6V — CSI cameras on Rockchip Linux are Phase 2; triggers move to Phase 3

**Status:** accepted, 2026-12-15 (user, CSI planning task, Q1, Q2, Q8 and Q15). Absorbed into
[`specs/phase2-csi.md#1-goal-and-scope`](../../specs/phase2-csi.md#1-goal-and-scope),
[`specs/phase2-csi.md#2-cameras-and-hardware`](../../specs/phase2-csi.md#2-cameras-and-hardware),
[`specs/phase1-bridge.md#1-goal-and-scope`](../../specs/phase1-bridge.md#1-goal-and-scope),
2026-12-27 (no PR yet).

## Decision

1. The bridge takes MIPI CSI cameras on Rockchip Linux only: the LuckFox Aura (RV1126B) first,
   then the RK3668-class board. Windows and the laptop stay USB only.
2. The Rockchip code is behind the cargo feature `rockchip`. This is an exception to the Phase 1
   rule that no code depends on Rockchip hardware: a build without the feature runs on any system,
   with the same code as before.
3. CSI capture and H.264 become Phase 2. GPIO triggers, strobe and action commands become Phase 3.
4. The 4-lane CSI ports come first, for 2 CSI cameras. The 2+2-lane split comes later. The device
   has at most 4 stream channels, USB and CSI together.
5. The sensors, in order of work: OV9281, VEYE RAW-MIPI-AR0234M, VEYE MV-MIPI-GMAX4002M. The
   lowest mode is 1280x720 at 30 fps.

## Reason

- No x86 laptop has an external CSI input, so CSI is a Rockchip feature.
- A cargo feature keeps the Phase 1 build and its tests the same on each system.
- CSI with hardware encoding gives global-shutter mono sensors at higher rates than the USB
  cameras, and the trigger work needs CSI modules first.

## Alternatives rejected

- **CSI as Phase 3, after the triggers.** The trigger work needs the CSI modules, whose strobe
  and trigger pins the triggers use.
- **A separate program for the Aura.** It would duplicate GVCP, GVSP and the clock code.
