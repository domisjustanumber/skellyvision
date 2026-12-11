# DY92 — Packet pacing with fq, packet size up to 9000 with the test packet, and a 900 Mbit/s limit

**Status:** accepted, 2026-12-10 (user, Phase 1 review rounds one and two, Q9, Q13 and Q14). Absorbed into [`specs/phase1-bridge.md#gvsp-stream-channels`](../../specs/phase1-bridge.md#gvsp-stream-channels), [`specs/phase1-bridge.md#8-network-and-pacing`](../../specs/phase1-bridge.md#8-network-and-pacing), 2026-12-11 (at landing, before the first push; no PR yet).

## Decision

1. Each stream channel paces its packets, so that one frame goes out over about 70% of the frame
   interval.
2. The pacing uses `SO_MAX_PACING_RATE` on the socket of each stream, and the fq qdisc on the egress
   interface enforces it. The bridge checks for fq at start-up and warns when fq is not set. The
   deployment notes give the root step that sets fq.
3. The pacing rate is a high percentile of the recent frame sizes divided by 0.7 times the frame
   interval. The share of the stream of the throughput limit caps it.
4. The bridge honours `GevSCPD` as an extra gap between packets, on top of the pacing rate.
5. The packet size is 1500 bytes by default. `GevSCPSPacketSize` can set it up to 9000 bytes. The
   receiver finds the working size with the test packet.
6. The bridge uses UDP segmentation offload (`UDP_SEGMENT`) where the NIC supports it.
7. `DeviceLinkThroughputLimit` is 900 Mbit/s by default, and the bridge divides it across the active
   streams. The measured bitrate of each stream is readable.
8. The bridge does not use ETF or `SO_TXTIME` offload.

## Reason

- A burst of a full frame can overflow the receive buffers of the NIC and of the receiver. Pacing
  spreads the packets and leaves time for the next frame.
- The gain of jumbo frames is mostly CPU load. At 400 Mbit/s, 1500-byte packets are about 34,000 per
  second, and 9000-byte packets are about 5,600 per second. The saving on the wire is about 3%.
- Each hop must support the packet size. Many laptop and USB Ethernet adapters and some cheap switches
  do not support 9000 bytes. A mismatch drops each large packet with no error, so the test packet is
  a must-have.
- Two AR0234 cameras at 1080p120 can come near the real rate of a gigabit link. A visible limit and a
  visible bitrate show the headroom.
- The Rockchip stmmac glue does not support ETF offload (spec section 8, verify).

## Not repeated

- Do not make 9000-byte packets the default. A path that does not support them drops each large
  packet with no error.
