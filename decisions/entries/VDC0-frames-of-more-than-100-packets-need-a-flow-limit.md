# VDC0 — With the default `flow_limit` of fq, each frame of more than 100 packets loses packets

**Status:** evidence, 2026-12-27 (the open test of [ADR-Q5NX](Q5NX-kernel-packet-pacing-in-the-aura-image.md)).

## Decision

This entry decides nothing. The fq command that the bridge and the test plan give has now
`flow_limit 10000`, as the open work of [ADR-Q5NX](Q5NX-kernel-packet-pacing-in-the-aura-image.md) asked.

## Reason

- The bridge gives each packet of a frame to the kernel at once, with a send time. So the packets of a
  frame wait in fq together. fq drops each packet above `flow_limit`, and the bridge gets no error.

## Evidence

One LuckFox Aura (kernel 6.1.141),
iproute2 6.14.0, and a Windows computer connected by Ethernet at 1000 Mbit/s with viva-genicam 0.13.1 and
the branch `dom/h264-payload`. The bridge sent JPEG files (`replay`) at 1280x800 and 30 fps in packets of
1500 bytes. Each run is 7 s, with no packet resend. Script: `scripts/VDC0-large-frames.py`.

| Frame | `flow_limit` | Runs | Packets that fq dropped | Complete frames | Incomplete frames |
|---|---|---|---|---|---|
| 41 kB, approximately 31 packets | 100 | 1 | 0 | 211 | 0 |
| 41 kB, approximately 31 packets | 10000 | 1 | 0 | 211 | 0 |
| 559 kB, approximately 388 packets | 100 | 3 | 43,759 to 43,960 of 81,904 | 0 | 208 |
| 559 kB, approximately 388 packets | 10000 | 3 | 0 | 211 | 0 |

- `tc -s qdisc` counted the drops as `flows_plimit`. The statistics of the bridge counted no dropped
  frame.

## Consequences

- A Linux computer with fq and no `flow_limit` option loses each large frame. `gige-bridge check-net`
  and the start of the bridge do not give a warning about this.
- Frames between 31 and 388 packets were not tested.
