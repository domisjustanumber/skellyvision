# D6VP — The Aura copies its running version to a slot that has no good version

**Status:** accepted, 2026-12-31 (user: "yes" to a copy of the good version after a failed update. The details are of the
implementation). It is not absorbed: no normative document covers the image of the Aura.

## Decision

1. After each start, `skellyvision-update` looks at the slot that is not in use. When that slot has no good version, the
   service copies the running version to it, and marks it good. This occurs when no update is on trial and no receiver
   has control of the bridge.
2. The service reads the copy back from the memory chip. It marks the slot good only when the copy is equal.
3. A slot that a person filled with `rauc install` stays, because it is the primary slot until the next start.
4. The copy also occurs when the automatic updates are off.
5. The device keeps two slots.

## Reason

- After a return ([ADR-GMB2](GMB2-the-aura-installs-its-own-updates.md)), the other slot held the bad version until the
  next update. In that time, the device had one good version only.
- When a camera uses the USB-C port, no computer can repair the device over that port. So a second good version is worth
  more.
- A copy of the slot works for each version. A saved bundle works only for a version that came as an update.

## Consequences

- `rauc status --detailed` can show the name of the bad bundle for the slot, because RAUC did not write the copy.
- The bad version is not on the device after the copy. The log and `skellyvision-update status` give its name and the
  reason.

## Alternatives rejected

- **A third slot.** The memory has the space, but the A/B data of U-Boot has two slots. A third slot needs a changed
  U-Boot and a new partition table, thus a full flash over USB. An update cannot repair a bad U-Boot.
- **Wait for the next update.** It writes the bad slot and not the good one, so it is safe too. But the device has no
  second version until then.

## Evidence

One test on a LuckFox Aura on 2026-12-31, on a network with a switch and a router. No person gave a command to the device.

1. The Aura got a test version with a bridge that cannot start. It found the version on the network, waited 30 minutes
   with no receiver, and installed it in slot B.
2. The cameras sent no frames for 5 minutes. The Aura started the version in slot A again.
3. After 10 s it copied its version to slot B. The copy and its check took 8 s.
4. The two system slots were equal in their 10211 blocks of 4096 bytes, and the two boot slots were equal in full.
5. The Aura then started from the filled slot B. The version was correct, the bridge started, and SSH took the key.
