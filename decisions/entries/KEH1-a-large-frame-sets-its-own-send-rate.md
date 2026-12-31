# KEH1 — A frame that is larger than the frames before it sets its own send rate

**Status:** accepted, 2026-12-31 (user, with the word to merge; the agent proposed it on 2026-12-29 after a
measurement of the loss at a sudden change of brightness).
Absorbed into [`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), 2026-12-31 (#9).

## Decision

The need of a stream is its pacing rate for the larger of two sizes: the high percentile of the recent frame
sizes, and the size of the frame that it sends now. The rest of
[section 8 of the spec](../../specs/phase1-bridge.md#8-network-and-pacing) stays. When this entry is accepted,
the line "Pacing rate" of that section gets this rule.

## Reason

- The send queue holds 2 frames. After a change from a dark to a bright picture, the high percentile of the last
  60 frames stays at the small size for some frames. Each large frame then takes some frame intervals, and
  the queue drops the frames that come in that time.
- The bridge knows the size of a frame before it sends it, so it does not need to guess.

## Consequences

- A single large frame, for example a key frame of H.264, goes at a higher rate than before. It spreads over 70%
  of the frame interval, as each other frame. The sum of all streams stays below the limit
  ([ADR-DQG1](DQG1-the-streams-share-the-throughput-limit-by-need.md)).

## Evidence

[`KEH1-brightness-change.py`](../scripts/KEH1-brightness-change.py) with the USB camera of an Aura at 1280x800
and 120 fps, 2026-12-29. Each change takes the exposure from 100 µs to 8 ms and the gain from 16 to 255, and the
frames from 21 kB to about 115 to 137 kB.

| Program | Changes | Lost frames for each change |
|---|---|---|
| `main` at 4ea77e5 | 10 | 20 to 21 (204 in all) |
| The same with this rule | 10 | 2 to 3 (28 in all) |

The test `a_sudden_change_to_large_frames_loses_two_at_most` in `src/gev/sender.rs` lost 14 frames in each of 5 runs
without this rule. It passed in each of 10 runs with it.

Not found: the cause of the last 2 to 3 frames. Not measured: H.264 key frames with this rule on the board, and
this rule together with the split by need.
