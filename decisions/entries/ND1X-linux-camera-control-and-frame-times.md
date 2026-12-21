# ND1X — Linux camera control: exposure after the first frame, PTS from the last packet, and a new open after a stall

**Status:** accepted, 2026-12-21 (user, first test on a LuckFox Aura). Absorbed into [`specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc`](../../specs/phase1-bridge.md#recovering-start-of-exposure-from-uvc), [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-21 (at landing, before the first push; no PR yet).

## Decision

1. The PTS and the SCR of a frame come from the last metadata block that has a PTS.
2. The bridge measures the rate of the device clock. A fit with a small spread is good, also when the
   camera declares a different rate.
3. When a recovered time is earlier than the last timestamp, the timestamps hold for up to 200 ms.
   Then the recovered clock takes over. This rule also applies on Windows.
4. On Linux, the bridge sets the exposure and the gain after the first frame. It discards that frame
   and the next 4 frames.
5. The bridge sets `exposure_dynamic_framerate` to 0. It sets `backlight_compensation` to 0 in manual
   exposure, and to the default of the camera in auto exposure.
6. The capture queue has 8 buffers.
7. Each frame reports the exposure and the gain that the bridge sent to the camera.
8. A camera that does not start, or that gives no frame for 2 s and for 10 frame times, opens again.
9. The bridge asks a camera only for the controls that it uses.

## Reason

The user asked for a comparison with the camera tests of SkellyCam on Linux, and for an update of the
bridge. Those tests use V4L2 and the metadata node, as the bridge does. They showed the camera
behavior behind rules 1, 2, 4, 5 and 6. Their results are not published yet. The runs below confirm
rules 1, 2, 3 and 4 with the bridge.

## Consequences

- A stream starts 5 frames later.
- A read-back of a control does not show that the camera uses the value. Only the image shows it.

## Evidence

Tool: `gige-bridge record` and `gige-bridge rx`, version 0.1.0, 1280x720 MJPEG. "Before" is the code
with only the change of [ADR-2TAE](2TAE-ehci-host-frame-number-wraps-at-512.md). The images are not
kept.

DECXIN (1bcf:2cd1) on a LuckFox Aura, 120 fps, gain 32, one recording of 480 frames for each value:

| Measurement | Before | After |
|---|---|---|
| Mean brightness of frame 400 at 500 µs and at 6000 µs (0 to 255) | 29.8 and 20.8 | 2.9 and 26.6 |
| Median time from timestamp to arrival, 500 µs and 6000 µs | 18.94 ms and 18.52 ms | 10.33 ms and 10.59 ms |

- The timestamp moved by approximately one frame time (8.323 ms).
- Before rule 3, one stream of 10 minutes used the fallback timestamp for its first 907 frames. After
  rule 3, 6 stream starts used it for 13 to 20 frames.

Global Shutter Camera (32e4:5234) on a laptop with an xHCI host, 600 frames for each run:

- The camera declares 48 MHz. The fitted rate was 124.69 MHz in 6 of 6 runs.
- After the first 60 frames, the standard deviation of the interval was 0.0007 ms at 120 fps and
  0.0029 ms at 200 fps. There were no sequence gaps.
- The images were almost black at each exposure, so these runs do not show that the exposure works.
- Before rule 9, `gige-bridge cameras` stopped with a panic on this laptop. The `v4l` crate 0.14.0
  does not know the rectangle control type of a new kernel.

Unit tests cover rules 1, 2, 3 and 8.

## Alternatives rejected

- **OpenCV.** It does not give the PTS.
- **Repeat the stop of a stream until its USB bandwidth is free.** The bridge has not shown this
  fault.

## Not repeated

- Do not set `backlight_compensation` above 0 on the DECXIN. In the SkellyCam tests, 1 lowered the
  frame rate and 2 to 4 stopped the images with no error.
