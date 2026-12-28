# 3K2Z — An Aura with no config file starts and streams three cameras

**Status:** evidence, 2026-12-27.

## Question

Does an image with the default config of [ADR-4W2G](4W2G-a-new-aura-streams-with-no-login.md) stream with no
login and no `/userdata/bridge.toml`?

## Evidence

One LuckFox Aura with two OV9281 over CSI and one USB OV9281, 2026-12-27. `tools\build-aura-image.cmd` made the
image `0.1.0+g7ebb954` on a Windows computer. `rauc install` wrote it to slot B. Before the restart, the
config file of the user got a different name.

- The board started from slot B, and both slots had the status good. The bridge ran with `default.toml`.
- The bridge stopped 3 times, because the interface had no address yet, and then started. It had 3 of 4
  cameras 16 s after the first try.
- One run of 30 s with `scripts/3K2Z-three-streams.py`, received on Windows over a direct cable, all three
  streams at once: 3591, 3590 and 3582 complete frames, and none lost. The fq qdisc dropped no packet.
- Before a second restart, the file `usb-cameras.json` was changed so that the USB camera had channel 3.
  After the restart, it had channel 3.

## Limits

- One board, one image and one run. The device was not new: its data partition had other files.
- A start with one CSI camera or none, and two USB cameras, were not tested.
