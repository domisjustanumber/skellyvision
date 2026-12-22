# ZQB8 — PTP is an option next to the timestamp latch, and an Aura can be the PTP master

**Status:** accepted, 2026-12-22 (user, in a planning review). The rules for the receiver are in
[section 10](../../specs/phase1-bridge.md#10-receiver-requirements-for-skellycam) of the Phase 1 spec. The
rules for the bridge are in [section 6](../../specs/phase1-bridge.md#ptp).

## Decision

1. The timestamp latch stays the default sync method, on Linux, Windows and macOS. The receiver runs it
   for the full recording, also when PTP is locked.
2. The bridge gets PTP (IEEE 1588) as an option, with the standard GenICam feature names, for example
   `PtpEnable` and `PtpStatus`. It uses the default PTP profile.
3. PTP is off until the receiver or the config file turns it on. It does not change while a stream is
   active, because the timestamps then jump.
4. An Aura can be the PTP master or follow one. The PTP election chooses the master. A better clock on the
   network wins, for example a PTP clock or a Linux PC with hardware timestamps.
5. The PC does not need PTP. It maps its clock to the shared time of the Auras with the latch.
6. When the master is lost, the recording continues. Each Aura runs on its own clock with no jump, and
   the status shows the loss. The latch still maps each Aura to the PC.
7. When the master comes back during a stream, a small difference goes away gradually. A large difference
   waits until no stream is active. The implementation sets the limit between the two.
8. The goals are 50 µs with the latch, and 1 µs between two Auras with PTP. They are not measured yet.
9. The sequence of the work: measure the latch; add PTP to the Aura and test it with a Linux laptop; test
   the latch on Windows and macOS; test two Auras.

This changes rule 5 of [ADR-QG77](QG77-host-sync-by-timestamp-latch-ping-pong.md), which had no
IEEE 1588 in Phase 1. Its other rules stay.

## Reason

- The user wants the sync methods of the GigE Vision standard, on Linux, Windows and macOS.
- The Ethernet of the Aura has a PTP clock with hardware timestamps. The Ethernet of the test laptop has
  software timestamps only, so PTP on that laptop has no large advantage.
- We found a PTP client in Windows [@microsoft-windows-ptp-client], and no PTP master. For macOS we found
  only ptpd [@wikipedia-ptpd], and we did not find if a person maintains it.
  So the PC cannot be the only master.
- Cameras on one Aura use one clock. PTP helps for two or more Auras, and for other PTP devices.

## Alternatives rejected

- **chrony.** It is not a method of the GigE Vision standard. The user dropped it.
- **Wi-Fi.** The user dropped it. The laptop and the driver of the Aura showed no hardware timestamps for
  it.
- **The PC as the only PTP master.** It does not work on Windows and macOS with the tools of the system.

## Open work

See [open-work.md](../open-work.md).
