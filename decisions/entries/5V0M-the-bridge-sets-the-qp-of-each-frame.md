# 5V0M — The bridge sets the QP of each H.264 frame, not the rate control of MPP

**Status:** accepted, 2026-12-27 (user; from a task that the user asked for). Absorbed into
[`specs/phase2-csi.md#4-encoding`](../../specs/phase2-csi.md#4-encoding),
2026-12-27 (no PR yet).

## Decision

1. With the MPP encoder, the bridge gives each frame its QP (`KEY_ENC_FRAME_QP`). The rate control of MPP
   is off (mode `FIXQP`).
2. The limit of a frame is the bitrate limit of the source divided by its frame rate. When a frame is over
   the limit, the next frame gets a QP that is higher by the number of steps that the size asks for, with
   6 steps for a factor of 2. When a frame is more than 3 steps under the limit, the QP goes half of the
   way down. Else the QP stays.
3. The QP stays between `BridgeEncoderQpMin` and `BridgeEncoderQpMax`. The first frame gets the middle.
4. The x264 encoder of the tests keeps its own rate control.

## Reason

- Each frame is an IDR frame, and the encoder gives it before the next picture goes in. So the size of
  the last frame is enough to choose the next QP.
- The rate control of MPP works on an average over seconds. With the limit of the stream near the size
  of the frames, it made frames that were much too small and then much too large. The bridge must then
  drop frames, because the pacing keeps to the limit.
- At 80 Mbit/s and less for two cameras, the bridge lost 10 % to 22 % of the frames. Now it loses none.

## Consequences

- When the picture is too complex for the limit at `BridgeEncoderQpMax`, the frames stay over the limit
  and the bridge drops frames, as before. A higher `BridgeEncoderQpMax` prevents this.
- After a sudden change of the picture, one or two frames can be over the limit.
- In a dark, noisy picture, one step of QP can change the size by 60 %, so the size can stay well
  under the limit.

## Evidence

2026-12-27, one LuckFox Aura with two OV9281 at 1280x800 and 120 fps, exposure 2 ms, gain 2, in a dark
room, MPP `060aa300`. `decisions/scripts/5V0M-throughput-limits.sh` ran each case one time for 18 s, with
the receiver (`gige-bridge rx`) on the Aura itself. "Before" is the program of the installed image. The
table gives the frames that the bridge dropped, of 2154 captured, for camera 0 and camera 1.

| Limit for both streams | Before, packet 9000 | Now, packet 9000 | Now, packet 1500 |
|---|---|---|---|
| 16 Mbit/s | 394, 380 | 0, 0 | 0, 0 |
| 24 Mbit/s | 463, 469 | 0, 0 | 0, 0 |
| 40 Mbit/s | 464, 468 | 0, 0 | 0, 0 |
| 80 Mbit/s | 222, 245 | 0, 0 | 0, 0 |

- The longest time from the exposure to the last packet was 12 to 18 ms now, and 31 to 75 ms before.
- At 200 and 900 Mbit/s no frame was lost, before or with a first form of this rule. There the limit is
  far above the size of the frames.
- With a gap of 2 steps in place of 3, one camera lost 7 frames at 16 Mbit/s with packets of 1500.
- The stream did not go over a cable, so this does not test the network.

## Alternatives rejected

These were tried with test pictures on the board. The runs were not kept.

- **A short window (`rc:stats_time` = 1).** The size still swung, and the first second was too large.
- **The modes CBR, AVBR and SMT of MPP.** CBR kept a steady size at some limits, but was over the limit at
  20 and 100 Mbit/s. AVBR swung less. SMT did not keep to the limit.
- **A new try of a large frame (`rc:max_reenc_times`).** It changed nothing.

## Open work

None.
