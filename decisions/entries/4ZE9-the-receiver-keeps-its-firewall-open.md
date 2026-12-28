# 4ZE9 — The receiver sends its packet to the stream port again while a stream is open

**Status:** accepted, 2026-12-27 (user; from a test that the user asked for). Absorbed into
[`specs/phase1-bridge.md#10-receiver-requirements-for-skellycam`](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam),
2026-12-27 (no PR yet).

## Decision

Add this rule to item 3 of section 10 of the Phase 1 spec, after the rule of
[ADR-RZB5](RZB5-the-receiver-opens-its-firewall-for-the-stream.md):

- While the stream socket is open, send the same packet again at least each 30 s, also when no frame
  comes.

The `rx` and `record` commands of the bridge do this each 20 s.

## Reason

- Windows Firewall closes the way after 60 s to 120 s with no packet. A stream that starts, or that
  goes on, after a longer pause does not arrive. The receiver sees no error.
- Such a pause occurs when a receiver opens its streams and starts the cameras later, or when a
  camera waits for a trigger.
- A stream with no pause keeps the way open by itself. So a recording with a constant frame rate is
  not at risk.

## Consequences

- SkellyCam and the viva-genicam fork send the packet one time only. They need this change.
- The bridge does not change: it ignores the packet.

## Evidence

One run, 2026-12-27, with `decisions/scripts/4ZE9-firewall-pause.py` on Windows 11 (build 26300) with
Python 3.13.13 and on one LuckFox Aura with Python 3.12.11, on a direct Ethernet cable. The port had the
Public profile, and no inbound rule named the program, before and after the run. Each case ran 3 times,
each on its own pair of ports. The table gives the runs in which all 10 packets after the pause arrived.
In each other run, none arrived.

| Pause | One packet, then the pause | A stream of 5 s, then the pause | One packet each 30 s in the pause |
|---|---|---|---|
| 30 s | 3 of 3 | 3 of 3 | |
| 60 s | 3 of 3 | 3 of 3 | |
| 90 s | 0 of 3 | 1 of 3 | |
| 120 s | 0 of 3 | 0 of 3 | |
| 300 s | 0 of 3 | 0 of 3 | 3 of 3 |
| 900 s | 0 of 3 | 0 of 3 | 3 of 3 |

- A stream of 2 packets each second with no pause, to which the receiver sent only its first packet:
  all packets arrived for 300 s and for 900 s, in 3 of 3 runs each.
- A port to which the receiver sent nothing got no packet, in 3 of 3 runs. So the firewall did block.
- A run before this one, with an earlier form of the script, gave 1 of 3 at 120 s after a stream. Its
  900 s cases do not count, because a firewall rule for its Python was made during the run.

This is one PC and one firewall. Linux and macOS firewalls are not tested.

## Alternatives rejected

- **An inbound rule for the program.** It needs an administrator on each receiver.
- **A packet from the bridge in a pause.** GVSP has no such packet, and other receivers do not know it.

## Open work

See [open-work.md](../open-work.md).
