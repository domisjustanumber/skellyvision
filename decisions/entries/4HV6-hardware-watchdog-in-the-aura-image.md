# 4HV6 — The LuckFox Aura image uses the hardware watchdog

**Status:** accepted, 2026-12-22 (user, after the tests on the board). It is not absorbed: no normative
document covers the image of the Aura.

## Decision

1. The device tree of the image turns on the watchdog of the RV1126B
   (`kernel/dts/rv1126b-aura-watchdog.dtsi`). It gives the driver a reset line, so that the driver can
   stop the watchdog.
2. The start-up script `S03watchdog` feeds the watchdog each 5 s. When the feeding stops, the watchdog
   resets the board.
3. The start-up has a limit of 120 s from the start of the kernel. `S98rauc-mark-good` makes the file
   `/run/start-up-done`. With no such file at the limit, the feeding stops.
4. At a shutdown, the script stops the watchdog.

## Reason

- The kernel starts again after a panic
  ([ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md)). A hang with no panic stays until
  a person removes the power.
- U-Boot goes back to the other slot only when it counts failed starts
  ([ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md)). A new slot that hangs in its start-up makes
  no new start, so U-Boot counts one try only.
- A start of the image is complete in approximately 25 s, so 120 s leaves time for a first start.
- With no reset line, the driver cannot stop the watchdog, and it resets the board after `halt`.

## Consequences

- The watchdog does not see a bridge that hangs while the rest of the system works. `S60gige-bridge`
  starts the bridge again only when it ends.
- A hang in U-Boot, or in the kernel before `S03watchdog`, is not covered.
- A hang during a shutdown is not covered after the script stops the watchdog.
- A slot that is already marked good and then hangs at each start does not fall back, because U-Boot
  does not count its tries.

## Evidence

- `tools/tests/test_aura_image.py` runs the script under `sh`, `bash` and BusyBox: the feeding, the
  stop, and the limit of the start-up.
- The board with the image of commit `810b53f`, 2026-12-22, one run of each test:
  - After `kill -9` of the feeding process, the board reset in 30 s. USB was back 7 s later.
  - With no `/run/start-up-done`, the feeding continued to the limit of 120 s, and the board reset at an
    uptime of 148 s. The file was removed by hand on a system that had started. No start-up script hung.
  - After `halt`, the board stayed stopped for the 75 s of the test.

## Alternatives rejected

- **The `watchdog` program of BusyBox.** It feeds the watchdog also when the start-up hangs.
- **A watchdog that a shutdown cannot stop.** The board then starts again after `halt`.

## Open work

See [open-work.md](../open-work.md).
