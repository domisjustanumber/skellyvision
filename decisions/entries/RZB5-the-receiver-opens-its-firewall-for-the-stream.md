# RZB5 — The receiver sends one packet to the stream port, so its firewall lets the stream in

**Status:** accepted, 2026-12-23 (user; the agent proposed it after the tests on Windows). Absorbed into
[`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam), 2026-12-23 (at landing, before the first push; no PR yet).

## Decision

Add this requirement to item 3 of section 10 of the spec:

- For each stream channel, before the packet size test, read the SCSP register (`GevSCSP`). When it is
  not 0, send one UDP packet from the stream socket to that port of the bridge.

## Reason

- A stateful firewall drops the first packet of a stream, because the receiver did not send a packet to
  that port before. After the receiver sends one, the stream is the answer to it.
- The user then needs no inbound firewall rule on the receiver.
- The bridge gives the port already. It needs no change.

## Evidence

The desktop, the cable and the Aura are those of [ADR-Z3TW](Z3TW-the-timestamp-latch-on-windows.md). The Ethernet port had the Public profile of Windows
Firewall, which blocks inbound packets by default. Another agent session made the runs.

| Program | Inbound rule for the program | Result |
|---|---|---|
| Commit `d4fcc2c`, sends no packet | none | `rx` stopped with "no test packet arrived" |
| Commit `945db6b`, sends one packet | none | One run of 10 s: two CSI cameras, 1196 and 1195 frames, no missing block |

- Three rules with no program allowed the UDP ports 53, 54925 and 54955. The stream ports of the run were not
  recorded. A match is very unlikely, but it is not excluded.
- A normal `rx` started at once after an `rx` that stopped with an error. So the control was released.

## Consequences

- This is one PC and one firewall. macOS is not tested.
- A firewall forgets a port after some time with no packet. A long pause between the packet and the stream,
  or in the stream, is not tested.

## Open work

See [open-work.md](../open-work.md).
