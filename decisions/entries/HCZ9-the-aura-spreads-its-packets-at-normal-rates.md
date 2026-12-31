# HCZ9 — The Aura spreads its packets at normal rates; at 505 Mbit/s it has short stalls

**Status:** evidence, 2026-12-29 (measurement of an agent).

## Measurement

At normal settings, the packets of three streams leave the board with no burst. With very large H.264 images, the board
sends nothing for 0.9 to 2.2 ms some times in a run, and then sends up to 50 packets at once. The computer that receives
the streams adds bursts of its own.

One LuckFox Aura, image `0.1.0+gb25711b` with the equal split of the limit, kernel 6.1.141, 2026-12-29. Two OV9281 were
on CSI and one on USB, each at 120 fps. A direct 1 Gbit/s cable went to an Intel I226-V of an idle Windows computer.
Packets had 1500 bytes.

`scripts/HCZ9-pace-tap.py` runs on the board. The kernel gives it the time of each packet after the fq qdisc, when the
packet goes to the network driver. `scripts/HCZ9-pace-recv.py` runs on the computer and takes the time at which a Python
program gets each packet. `scripts/HCZ9-pace-report.py` compares the two. Three runs of 20 s for each case. The recorder of
the board lost no packet, and each recorded packet came to the computer.

| Value, all streams together | Normal, board | Normal, computer | Large, board | Large, computer |
|---|---|---|---|---|
| Mean bitrate | 180 Mbit/s | 180 Mbit/s | 505 Mbit/s | 505 Mbit/s |
| Most packets with no space between them | 8 | 26 | 50 | 92 |
| Highest rate in 1 ms | 425 Mbit/s | 530 Mbit/s | 1329 Mbit/s | 1476 Mbit/s |
| 99 % of the rates in 1 ms are below | 284 Mbit/s | 285 Mbit/s | 775 Mbit/s | 787 Mbit/s |

"Large" is `BridgeEncoderQpMax` at 10: 193 and 178 Mbit/s of H.264, and 136 Mbit/s of JPEG. A rate above 1000 Mbit/s
is the rate at which the packets go to a queue. The cable cannot carry it.

- One image takes 68 to 73 % of the frame interval. The spec gives 70 %.
- The large case had 6 to 17 stalls of 0.9 ms or more in 20 s. The normal case had 3 in 60 s, all at the start of one run.
- The cameras do not start their images together. The two CSI cameras stayed approximately 3 ms apart. All three streams
  send at the same time for 24 to 32 % of the time.

## Not repeated

A recorder that reads each packet in Python took so much of the processor that it made stalls itself: approximately 10 %
of the large images were slow, against 0.1 % with no recorder. `pace-tap.py` lets the kernel fill a ring in memory, and
sleeps.

## Limits

- The cause of the stalls is not proven. The network driver clears the sent packets after 25 packets, or 1000 µs after
  the last one, and many stalls are approximately 1 ms long.
- The test cannot tell the network card, Windows and the Python program of the computer apart.
- No switch and no second board were in the test.
