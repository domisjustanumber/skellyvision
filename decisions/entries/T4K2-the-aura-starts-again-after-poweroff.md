# T4K2 — The power chip of the Aura switches off at `poweroff` and starts again while the supply is connected

**Status:** evidence, 2026-12-27 (an item of the open work).

## Decision

This entry decides nothing. To disconnect the supply safely, use `halt`.

## Evidence

One LuckFox Aura with its supply connected during all runs. Script: `scripts/T4K2-power-chip.sh`. The time
is from the command to the first SSH login. The two codes are the registers `ON_SOURCE` and `OFF_SOURCE` of
the RK801 power chip, which the kernel writes to its log at the start.

| Action | Runs | Back after | `ON_SOURCE` | `OFF_SOURCE` |
|---|---|---|---|---|
| State before the first run | 1 | | 0x20 | 0x00 |
| `poweroff` | 3 | 26 to 30 s | 0x20 | 0x20 |
| `reboot` | 3 | 26 to 27 s | 0x20 | 0x20 |
| `DEV_OFF` of the RK801, written by hand | 2 | 25 to 26 s | 0x20 | 0x20 |

- `OFF_SOURCE` changed from 0x00 to 0x20 at the first `poweroff`. So the chip did switch off. A write does
  not clear the register, and `reboot` leaves it as it is.
- The reason for the start was 0x20 at each start, also before the first `poweroff`.
- Code facts, kernel 6.1.141 of the SDK, `drivers/mfd/rk808.c`: `rk801_device_shutdown_prepare` gives
  the control pin of the chip the function "shutdown". `rk8xx_device_shutdown` sets `DEV_OFF`.
- No public data sheet of the RK801 was found, so the meaning of 0x20 is not confirmed. The driver gives
  bit 5 of the interrupt register the name `VDC_RISE`, which is a supply that comes on.

## Reason

- The two ways that the kernel driver has to switch the chip off gave the same result: the board starts
  again immediately. The most probable cause is that the chip starts when it has a supply. The circuit of
  the board then decides this, and not the software.
- The earlier times of 11 s and 27 s were for two different events: the USB connection and the
  network. They do not show an effect of the computer on the USB-C port.

## Alternatives rejected

- **More writes to registers of the chip.** The registers also set the supply voltages. Without a data
  sheet, a wrong write can damage the board.
