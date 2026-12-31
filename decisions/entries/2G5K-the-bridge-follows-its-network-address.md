# 2G5K — The bridge starts again when its network address changes

**Status:** accepted, 2026-12-31 (user, with the word to merge; the agent proposed it after the first use of a LuckFox Aura on a
network with a router).
Absorbed into [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-31 (#9).

## Decision

1. The bridge compares the address, the mask and the gateway of its network interface with its registers each second.
2. When they are different for 3 s and no application has control, the bridge starts again. Then the registers have the
   new address and the streams are sent from it.
3. An interface with no address, for example with no cable, is not a change.
4. When this entry is accepted, section 9 of
   [the Phase 1 spec](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug) gets these rules.

## Reason

- The bridge read the address only at its start. The Aura gave itself a link-local address, the bridge started, and
  then the router gave a different address.
- The discovery answer still named the link-local address. So a receiver found the device, sent its commands to an
  address that did not exist, and could not connect.
- A receiver that has control uses the address that it knows. The heartbeat ends the control when that address is gone.
- The bridge starts again in the same way for a new camera
  ([ADR-8S6F](8S6F-a-missing-camera-keeps-its-channel.md)).

## Alternatives rejected

- **Wait for an address from DHCP before the bridge starts.** A device on a direct cable never gets one, and an address
  can also change later.
- **Change the registers and the sockets of a running bridge.** This is more code for a rare event.

## Evidence

Before the change, on 2026-12-31: an Aura on a network switch answered on its DHCP address, and the discovery answer and
the register of the current address had the link-local address. A receiver stopped with "claim control: timeout" in 2 of
2 tries.

After the change, on the same day and the same network:

- The discovery answer has the DHCP address, and a receiver gets the three streams.
- A script took the DHCP address from the interface and gave it a link-local address. Then the old address came back.
  The bridge started again after each of the two changes.
