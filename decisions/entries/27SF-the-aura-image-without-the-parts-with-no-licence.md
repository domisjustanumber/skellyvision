# 27SF — The Aura works without the parts that have no licence, with and without the Wi-Fi firmware

**Status:** evidence, 2026-12-28.

## Question

Does the image of [ADR-QVN7](QVN7-the-user-adds-the-parts-with-no-licence.md) stream, and does the board stay up with
no Wi-Fi firmware and with a firmware file that has a fault? Do the features of
[ADR-R3P5](R3P5-the-bridge-shows-the-sensors-of-the-board.md) give the values of Linux?

## Evidence

One LuckFox Aura with two OV9281 over CSI and one USB OV9281, 2026-12-28. `tools\build-aura-image.cmd` made the image
`0.1.0+gb25711b` on a Windows computer.

- The bundle has 96 MB. The bundle of `0.1.0+g7ebb954`, with all parts, has 144 MB.
- `/oem` has the 13 files of `oem-files.txt`. The kernel no longer reports a proprietary module.
- Two runs of 30 s with `scripts/3K2Z-three-streams.py`, all three streams at once, with the Wi-Fi drivers
  loaded: 3591, 3590 and 3582 complete frames, then 3591, 3590 and 3581. None was lost.
- One run of `scripts/27SF-sensors.py`: `DeviceTemperature` was 48.9 °C, and Linux gave 49.7 °C a moment later. Each of
  the 8 voltages was within 3 mV of the value of Linux.

| Start | Runs | Result |
|---|---|---|
| With the firmware | 2 | `iw dev wlan0 scan` found 9 networks, the same number as with the older image |
| With no `/userdata/firmware` | 1 | No Wi-Fi module; the board was up after 56 s with no new start |
| `SWT6621S_DRAM_SDIO.bin` cut to 1000 bytes | 2 | The board stopped while the driver loaded and started again by itself. That start had no Wi-Fi, and the board stayed up for more than 60 s |

## Limits

- One board. The Wi-Fi was not connected to a network, and Bluetooth was not used.
- A new install with `update.img` was not tested. The data partition had files of earlier images.
- The voltages were not compared with a meter.
