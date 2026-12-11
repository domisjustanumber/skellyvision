# 058A — Cameras, hardware targets, performance targets and the development setup of Phase 1

**Status:** accepted, 2026-12-10 (user, Phase 1 review rounds one and two, Q10, Q11 and Q19). Absorbed into [`specs/phase1-bridge.md#2-cameras-and-hardware-targets`](../../specs/phase1-bridge.md#2-cameras-and-hardware-targets), [`specs/phase1-bridge.md#11-development-setup-and-acceptance-tests`](../../specs/phase1-bridge.md#11-development-setup-and-acceptance-tests), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. **Cameras.** The ELP AR0234 and DECXIN AR0234 boards use USB 3.0 and advertise 1080p120 MJPEG. The
   DECXIN OV9281 boards use USB 2.0.
2. **Targets, in order.** A Linux laptop (x86) first. Then the LuckFox Aura (Rockchip RV1126B). Then
   the Rockchip RK3588 successor that is expected in Q1 2027.
3. **No Rockchip code.** Phase 1 has nothing specific to Rockchip. The same code runs on the laptop and
   on the Aura.
4. **Performance targets.** Must have: 2x 720p120 on separate USB root ports, with zero frames dropped
   by the bridge over a 10-minute run. Must have where the camera can deliver it: 1x 1080p120 on an
   AR0234 over USB 3.0. Best effort, higher is better: 3 to 4 cameras, and 2x 1080p120 inside the link
   budget. Measured, not pass or fail: the bridge latency.
5. **Development setup.** The bridge runs on the Linux laptop with the cameras attached. The receiver
   runs on a second PC, over a direct cable or a switch. A loopback mode, with the bridge and the
   receiver on one machine, is for quick tests.

## Reason

- The user has a Linux laptop now. A laptop build makes the first tests fast, and it keeps the code
  free of one board.
- A USB 2.0 isochronous camera can send at most about 24.6 MB/s, about 200 KB for each frame at
  120 fps. Two such cameras on one USB 2.0 bus do not both get full rate. So the must-have target uses
  separate root ports.
- On the Aura, the four USB-A ports are USB 2.0 behind one hub, and the one USB 3.0 port is the Type-C
  OTG port (spec section 2).

## Alternatives rejected

- **An RK3588S board with the SoC GMAC, for example an Orange Pi 5, as the first target.** The user
  selected the laptop first, then the Aura.

## Not repeated

- Do not call all the cameras USB 2.0. The AR0234 boards are USB 3.0, and only the OV9281 boards are
  USB 2.0.
