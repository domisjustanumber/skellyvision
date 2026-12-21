# 41QJ — A USB 3.0 cable can link at 5000 Mbit/s and still lose frames, and the bridge log does not show it

**Status:** evidence, 2026-12-21 (cable checks with the ELP AR0234 on a LuckFox Aura).

## Decision

This entry records measurements of three USB cables. The cable check of the
[test plan](../../docs/phase1-test-plan.md#u1-check-each-usb-30-cable) comes from them.

- The link speed is not sufficient to accept a cable. Cable 1 linked at only 480 Mbit/s. Cable 2
  linked at 5000 Mbit/s and lost frames. Cable 3 linked at 5000 Mbit/s and lost none.
- The driver dropped the damaged frames before the bridge got them. Only the gaps in the sequence
  numbers and the trace of the driver showed the loss.

This entry is apart from [ADR-R2Y4](R2Y4-first-10-minute-runs-on-the-luckfox-aura.md) because most of
its raw logs were not kept. A new cable measurement can then replace it alone.

## Evidence

Hardware: LuckFox Aura, stock LuckFox Buildroot image, kernel 6.1.141, Type-C port. Camera: ELP
AR0234. Program: `gige-bridge` 0.1.0, with this command for each mode:
`gige-bridge record --usb-port <port> --width <w> --height <h> --fps <fps> --exposure-us 4000 --gain 190 --frames <n>`.

| Cable | Link on the Aura (Mbit/s) | Missing frames in the last check: 1,800 frames of 1080p at 120 fps, and 2,400 of 720p at 200 fps | Kernel messages `USB isochronous frame lost (-71)` |
|---|---|---|---|
| 1 (C-to-C) | 480 in the two plug orientations | not measured | not measured |
| 2 | 5000 | 28 and 28 | 57 |
| 3, same port | 5000 | 0 and 0 | 0 |

- Cable 1 also linked at 480 Mbit/s on a laptop port that gave 5000 Mbit/s with cable 2.
- Cable 2 lost frames in the two plug orientations. One bus reset also occurred with it.
- The logs of the last check, the link checks and the bus reset were not kept. Their numbers are
  from the notes of the session, and they cannot be calculated again.

The reports of one earlier set of runs at 5000 Mbit/s were available. The notes of the session
connect this set to cable 2. The reports do not name the cable.

| Mode | Frames | Missing frames |
|---|---|---|
| 1920x1080 at 120 fps, run 1 | 600 | 9 |
| 1920x1080 at 120 fps, run 2 | 600 | 5 |
| 1920x1080 at 60 fps | 300 | 7 |
| 1280x720 at 120 fps | 600 | 6 |
| 1280x720 at 200 fps | 1,000 | 4 |

Each gap in this set was one frame. The bridge log had no line about a damaged frame, also at the
`debug` level.

The `uvcvideo` driver had `nodrop=0`, so it dropped each damaged frame. No buffer had the error flag,
and the statistics of the driver in debugfs showed 0 errors. The kernel wrote the `-71` messages only
with the bit `0x80` in the `trace` parameter of `uvcvideo`.

### Limits

- Cable 2 did not stream on the laptop. The runs do not show if the cable alone is the cause, or the
  cable together with the port of the Aura.
- There was one cable of each type and one camera model.

## Not repeated

- Do not use a correct link speed, or a bridge log with no error, as proof of a good cable.

## Open work

See [open-work.md](../open-work.md).
