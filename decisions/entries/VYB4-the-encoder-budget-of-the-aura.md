# VYB4 — The encoder budget is 250 million pixels in each second

**Status:** accepted, 2026-12-27 (user; the rule to refuse is [ADR-X947](X947-encoder-budget-and-csi-modes.md), the number is new). Absorbed into
[`specs/phase2-csi.md#4-encoding`](../../specs/phase2-csi.md#4-encoding),
[`specs/phase2-csi.md#8-modes-and-the-encoder-budget`](../../specs/phase2-csi.md#8-modes-and-the-encoder-budget),
2026-12-27 (no PR yet).

## Decision

1. The budget of the encoder is 250 Mpx/s for all H.264 streams together, `ENCODER_BUDGET_PX_PER_S` in
   `src/encode/mod.rs`. One number applies to each size and to one or two streams.
2. The bridge refuses a write that would take the streams over the budget. It counts the source of the
   write and each other H.264 source that acquires. A frame rate or a video mode gets
   `INVALID_PARAMETER`. A start gets `ACCESS_DENIED`. The value stays as it was, and the log gives the
   reason.
3. A CSI camera does not offer a rate that is over the budget by itself.
4. The bridge reads only the start of an access unit, up to its first slice, to check its form and to
   get the fields of the GVSP leader.

## Reason

- With frames of a normal size, one stream alone gets 271 Mpx/s or more, and two streams together get
  336 Mpx/s or more. One number for both must be below the lower limit. 250 leaves 8 % there.
- Two OV9281 at 1280x800 and 120 fps need 246 Mpx/s, so they fit.
- With large frames, the CPU was the limit and not the encoder. Two full reads of each access unit
  took a part of that time.

## Evidence

Three runs, 2026-12-27, on one LuckFox Aura after a new start, with the test `encoder_budget` of
`src/camera/linux/csi/dma_heap.rs` (`gige-bridge` in release mode, feature `rockchip`, MPP `060aa300`).
Command: the test program with `--ignored --nocapture encoder_budget`. Each case codes pictures from
memory for 2 s as fast as it can, all-intra, 4:2:0 with flat chroma, at a limit of 200 Mbit/s for each
stream. The noise in the picture sets the size of the frames. The table gives the lowest and the highest
rate of the three runs in Mpx/s, for all streams together, and the size of a frame in kB.

| Mode | Streams | Noise 4 | Noise 16 | Noise 256 |
|---|---|---|---|---|
| 1280x720 | 1 | 271 to 274 (73 kB) | 185 to 186 (268 kB) | 93 to 94 (595 kB) |
| 1280x720 | 2 | 336 to 337 (72 kB) | 270 (337 kB) | 140 (616 kB) |
| 1280x800 | 1 | 275 to 278 (81 kB) | 186 to 190 (298 kB) | 94 to 98 (652 kB) |
| 1280x800 | 2 | 338 (80 kB) | 271 (375 kB) | 142 (678 kB) |
| 1920x1080 | 1 | 288 to 290 (160 kB) | 189 to 194 (650 kB) | 118 to 121 (1124 kB) |
| 1920x1080 | 2 | 344 (156 kB) | 280 (742 kB) | 165 (1248 kB) |
| 1920x1200 | 1 | 294 (176 kB) | 192 to 193 (722 kB) | 124 to 128 (1197 kB) |
| 1920x1200 | 2 | 348 (171 kB) | 286 to 287 (790 kB) | 172 to 173 (1349 kB) |
| 2048x1200 | 1 | 295 to 297 (183 kB) | 193 to 197 (772 kB) | 129 to 131 (1253 kB) |
| 2048x1200 | 2 | 348 (177 kB) | 285 (858 kB) | 179 (1398 kB) |

- One stream gets less than two because the test waits for each picture before it gives the next one.
  The bridge works in the same way.
- One earlier run, before rule 4, gave 197 Mpx/s for two streams of 1280x800 with noise 16 and 105 with
  noise 256, against 271 and 142 now.
- A camera did not stream in these runs.

## Consequences

- With very large frames, the encoder can get less than the budget. The bridge then drops frames and
  counts them. Two streams of 1280x800 at 120 fps had enough with frames of 375 kB, and not with
  frames of 678 kB. The limit of 200 Mbit/s for a stream gives 208 kB at that rate.
- The number is for the RV1126B. Another SoC needs its own measurement.

## Open work

See [open-work.md](../open-work.md).
