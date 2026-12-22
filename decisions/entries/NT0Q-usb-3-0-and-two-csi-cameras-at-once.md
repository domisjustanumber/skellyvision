# NT0Q — A USB 3.0 camera and two CSI cameras stream at once on the Aura

**Status:** evidence, 2026-12-22 (user connected the cameras; agent, two short runs).

## Decision

This entry holds measurements. It decides nothing.

## Evidence

- The LuckFox Aura had the image of commit `d9cd62a`, with fq and a send time for each packet
  ([ADR-CSJ1](CSJ1-a-send-time-for-each-packet-with-fq.md)). The packet size was 1500 bytes.
- Two OV9281 cameras were on the CSI ports, at 1280x800 and 120 fps. The third camera was an ELP AR0234
  that sends MJPEG. A laptop on a direct Ethernet cable ran `gige-bridge rx`. There was one run for each
  USB link. `decisions/scripts/R2Y4-rx-summary.py` gave the numbers.

| | USB 2.0 port, 40 s | USB-C port at 5 Gbit/s, 60 s |
|---|---|---|
| Mode of the ELP | 1280x720 at 120 fps | 1920x1080 at 120 fps |
| Frames of `CSI0`, `CSI1`, ELP | 4,789, 4,789, 4,621 | 7,189, 7,186, 6,997 |
| Missing, incomplete or sent again | 0 | 0 |
| Bit rate of `CSI0`, `CSI1`, ELP, in Mbit/s | 55.9, 93.2, 28.6 | 38.5, 91.8, 66.9 |
| Median frame of the ELP | 31 kB | 72 kB |
| CPU of the bridge, of one core | 77 % for 20 s | 79 % for 30 s |
| SoC temperature | 51.4 °C | 52.5 °C |

- The first frame of the ELP came after 1.5 s. Its first 18 and 19 frames had the timestamp fallback.
- The bridge ran with no camera on the USB-C port. When the ELP was connected there, the bridge started
  again and used it with no manual step, as [ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md) says.
- fq dropped no packet.

### Limits

- The runs were short. They do not show the temperature or the memory of a long run.
- The USB-C port also has the debug connection of the board (adb). A camera and a computer cannot use it
  at the same time.

## Open work

See [open-work.md](../open-work.md).
