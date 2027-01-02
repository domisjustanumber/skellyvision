# F37E — The bridge fills a link of 1 Gbit/s, and its bursts get shorter with its part of a shared link

**Status:** accepted, 2027-01-01 (the user asked for a full link with no network setting, and for a protection of a
receiver with many Auras; the numbers are the choice of an agent). Absorbed into
[`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), 2027-01-01 (at landing, before the first push; no PR yet).

## Decision

1. The bridge takes the next frame and prepares its packets in the last 2 ms before the last packet of the frame before.
   It still waits for that packet before it sends the next frame.
2. A group of packets has at most what the throughput limit of the device sends in 0.1 ms, and at most 12000 bytes as in
   [ADR-0NDG](0NDG-short-groups-of-packets-go-out-in-one-call.md). A group always has one packet or more.
3. `DeviceLinkThroughputLimit` is 950 Mbit/s by default. It was 900 Mbit/s.
4. The devices do not put their images in step with each other.

## Reason

- The link was idle while the bridge prepared a frame. That was 6 to 7 % of each frame interval, with each limit.
- A limit counts the IP and UDP headers, but not the 38 bytes of Ethernet for each packet. 950 Mbit/s is thus 974 Mbit/s on
  the cable, and approximately 920 Mbit/s of images. The rest is for the packets that go again and for the other traffic.
- Only the receiver knows all devices, and it gives each one a part of its port with `DeviceLinkThroughputLimit`. The
  parts keep the mean rate below the port. The bursts of all devices can still meet in the switch.
- Ten Auras with a port of 1 Gbit/s each cannot send more than a receiver with 10 Gbit/s takes.

## Consequences

- A receiver with a lower cap for each device gets less than the 920 Mbit/s.
- At a low limit, each packet has its own call. At 90 Mbit/s, that is 4 % of a core for each stream, and it was 2 %.

## Evidence

One LuckFox Aura with the image `0.1.0+g0105239` (kernel 6.1.197), 2027-01-01, 1 Gbit/s through a switch to a Windows
computer with a 2.5 Gbit/s link, packets of 1500 bytes, viva-genicam 0.13.1. "Before" is the program of the image, "after" has
rules 1 and 2. [`F37E-made-up-images.py`](../scripts/F37E-made-up-images.py) sends four streams of random bytes as JPEG images at
120 fps. One run for each line:

| Program | Limit | Images wanted | Images sent | Time | Dropped by the Aura |
|---|---|---|---|---|---|
| before | 900 | 850 Mbit/s | 815 Mbit/s | 5 s | 115 |
| before | 970 | 900 Mbit/s | 873 Mbit/s | 6 s | 100 |
| before | 990 | 900 Mbit/s | 889 Mbit/s | 6 s | 43 |
| before | 990 | 930 Mbit/s | 890 Mbit/s | 5 s | 119 |
| after | 990 | 860, 900, 920 Mbit/s | 861, 902, 922 Mbit/s | 6 s each | 0, 0, 0 |
| after | 970 | 900, 920 Mbit/s | 901, 922 Mbit/s | 6 s each | 0, 0 |
| after | 950 | 910 Mbit/s | 910 Mbit/s | 45 s | 0 of 21,903 |
| after | 950 | 910 Mbit/s | 910 Mbit/s | 45 s | 0 of 21,874 |
| after | 970 | 930 Mbit/s | 930 Mbit/s | 45 s | 2 of 21,883 |

A send buffer of 2 MB in place of 208 kB did not help the program "before": 892 Mbit/s with the limit 990. A sender thread
uses 17 % of a core or less at these rates.

`HCZ9-pace-tap.py` recorded 5 s of packets on the Aura, and [`F37E-bursts.py`](../scripts/F37E-bursts.py) counted them. One run for each
line:

| Program | Limit | Images | Longest burst of a stream | Most bytes in 1 ms |
|---|---|---|---|---|
| before | 90 Mbit/s | 75 Mbit/s | 8 packets | 24 kB |
| after | 90 Mbit/s | 75 Mbit/s | 1 packet | 13 kB |
| after | 300 Mbit/s | 270 Mbit/s | 2 packets | 47 kB |

No image was lost in these runs. [`F37E-switch-queue.py`](../scripts/F37E-switch-queue.py) calculates the longest queue in a switch, when
all Auras start their images at the same moment:

| Receiver | Auras | Before | After |
|---|---|---|---|
| 1 Gbit/s | 10 | 444 kB | 57 kB |
| 2.5 Gbit/s | 10 | 373 kB | 50 kB |
| 10 Gbit/s | 10 | 15 kB | 15 kB |
| 10 Gbit/s | 20 | 508 kB | 200 kB |

Not measured: two or more real Auras on one switch, real cameras at these rates, and a run above 45 s at 910 Mbit/s.

## Alternatives rejected

- **Packets of 9000 bytes.** They need a setting on the computer and on the switch, and the network chip of the Aura has
  a send memory of 8192 bytes.
- **A time slot for each Aura.** It needs clocks in step, and a receiver that plans all devices. The parts and the short
  bursts keep the calculated queue small without it.
- **A limit of 970 Mbit/s.** It leaves 0.5 % of the cable for all other traffic, and a run lost 2 images.
