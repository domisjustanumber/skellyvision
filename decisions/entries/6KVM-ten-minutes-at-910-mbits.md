# 6KVM — The Aura sends 910 Mbit/s of images for 10 minutes and drops 7 of 288,270 images

**Status:** evidence, 2027-01-01 (measurement of an agent).

## Measurement

One LuckFox Aura with the image `0.1.0+g0105239` and the program of
[ADR-F37E](F37E-the-bridge-fills-a-link-and-keeps-its-bursts-in-its-part.md), 1 Gbit/s through a switch to a Windows computer with
a 2.5 Gbit/s link, packets of 1500 bytes, viva-genicam 0.13.1.

[`F37E-made-up-images.py`](../scripts/F37E-made-up-images.py) with `CHANNELS=4`, `LIMIT=950`, 600 s and 910 Mbit/s. One run:

| Stream | Images | Dropped by the Aura | Lost on the network |
|---|---|---|---|
| 0 | 72,067 | 2 | 0 |
| 1 | 72,068 | 1 | 0 |
| 2 | 72,068 | 1 | 0 |
| 3 | 72,067 | 3 | 0 |

Each sender thread used 16 % of a core.

With the same program, SkellyCam recorded two OV9281 on CSI and one OV9281 on USB at 1280x800 and 120 fps for 10 minutes. It
received 71,935 of 71,936, 71,935 of 71,935 and 72,093 of 72,093 images. The cause of the one lost image is not known. One
run.

## Limits

- One board, one receiver and one long run of each kind. The images of the fast run came from files on the board.
- The fast run has a margin of less than 4 % to the limit. The drops show that the margin is small.
- Other programs ran on the computer.
