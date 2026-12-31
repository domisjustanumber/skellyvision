# 7Z4R — A longer queue in viva-genicam keeps the images while the receiver stops for 3 s

**Status:** evidence, 2026-12-30 (measurement of an agent).

## Measurement

The queue of viva-genicam held 16 images of a stream. A test version holds up to 512 images while they fit in 64 MiB, and at least
16 images. With it, a receiver that stopped for 3 s lost no image of three cameras. With the old queue, it lost 758 to 760.

One LuckFox Aura, image `0.1.0+g8f78fe8`, 2026-12-30, a direct 1 Gbit/s cable to a Windows 11 computer. The cameras were those of
[ADR-A2N9](A2N9-the-aura-streams-three-cameras-for-eight-hours-with-no-loss.md). "Old" is viva-genicam 0.13.1 with the H.264 and
firewall changes of the fork (commit 42049ef). "New" is the same code with the longer queue. The script
`scripts/7Z4R-stop-the-receiver.py` made two runs of each, in turn. The table gives the lost images of the two runs.

| What stopped, and for how long | Camera | Old | New |
|---|---|---|---|
| The threads that take the images, 0.2 s | `CSI0`, `CSI1`, USB | 7, 0, 7 and 7, 0, 8 | 0 |
| The same, 1 s | `CSI0`, `CSI1`, USB | 104, 13, 104 and 104, 13, 103 | 0 |
| The same, 3 s | `CSI0`, `CSI1`, USB | 342, 73, 343 and 343, 73, 344 | 0 |
| The same, 6 s | `CSI0`, `CSI1`, USB | 703, 163, 704 and 702, 163, 704 | 207, 79, 209 and 206, 79, 208 |
| The full program, 0.2 s | `CSI0`, `CSI1`, USB | 0 | 0 |
| The full program, 1 s | `CSI0`, `CSI1`, USB | 0, 18, 79 in each | 0, 18, 79 in each |

- When the full program stops, the thread that reads the socket stops too. Then only the socket buffer of 4 MiB keeps the packets, and
  the queue does not help.
- The two cameras with 120 fps reach the limit of 512 images, 4.3 s. `CSI1`, with 150 Mbit/s, reaches the limit of 64 MiB, 3.5 s.
- The highest memory of the program that the script saw was 156 MB with the new queue and 165 MB with the old one.

## Limits

- The stops were made on purpose, in a Python script. SkellyCam was not tested.
- A receiver that is always too slow gets older images than before, up to 4.3 s old at 120 fps.
- The script reads the memory at two moments for each stop, so it can miss the highest value.
