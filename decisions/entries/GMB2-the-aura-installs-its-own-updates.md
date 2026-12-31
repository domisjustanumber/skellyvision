# GMB2 — The Aura installs its own updates, tests them, and goes back when the cameras stop

**Status:** accepted, 2026-12-31 (user, after the tests on the board: automatic updates from a local computer first, with
a return to the old version and with no login over the network that uses a password). It is not absorbed: no normative
document covers the image of the Aura.

## Decision

1. The service `skellyvision-update` in the image looks for a new bundle 10 minutes after the start and then each day.
   It installs the bundle when no receiver had control of the bridge for 30 minutes. It takes control over GVCP before
   it stops the bridge, so it cannot interrupt a receiver. A person can start an update, and can turn the automatic
   updates off.
2. The higher SemVer version wins. For the same version, the later build time wins. The build time is in the signed RAUC
   manifest (`build`) and in `/etc/skellyvision-release`. An older build is never installed by the service.
3. A new version is on trial. The cameras that sent frames before the update must send frames again, and then the source
   of the updates must answer. Only then the slot is good. With no frames in 5 minutes, the device goes back to the old
   version. This changes rule 4 of [ADR-S83C](S83C-luckfox-aura-emmc-image-with-ab-slots.md): `S98rauc-mark-good` marks a
   slot good only when no update is on trial. The limit of the start-up in
   [ADR-4HV6](4HV6-hardware-watchdog-in-the-aura-image.md) is 600 s during a trial.
4. The device does not try a failed build again by itself. The version with the build time identifies a build.
5. The source is a setting: a web address with the files `update.json` and `bundle.raucb`, or `local`. With `local`, the
   device asks with a UDP broadcast on port 8477, and `tools/serve_updates.py` on a computer of the network answers. The
   image has `local`.
6. The device trusts the signature of the bundle only. It does not trust the source.
7. SSH takes a key only. The start-up script gives the options to `sshd`, because `sshd_config` is on `/userdata` and an
   update does not change it. A firewall rule of the device stops adb over the network. adb over the USB-C cable stays.
8. The image has no SSH key. `tools/add_ssh_key.py` writes the public key of the user to the device over the USB-C cable.
   The user selected this way: "Yes, use USB-C".

## Reason

- The device is an appliance. A person must not need a login to repair it after a bad update.
- All local builds have the same version number. SemVer ignores the text after `+`, so a second value must give the sequence.
- The computer and the device get their addresses from DHCP, or have link-local addresses. The image has no mDNS.
- A version that cannot reach the source can never get a repair, so the trial also tests the source.
- adbd has no password, no key and no setting for its network port.

## Consequences

- The first image with this service needs a manual `rauc install`.
- When the computer with the updates is off after an update, the trial goes on. After 6 starts with no answer, U-Boot
  goes back to the old version, and the build counts as failed. A person can start it again.
- The return is safe only when the old image can use the config file of the user
  ([ADR-8F7C](8F7C-a-config-problem-stops-only-its-own-camera.md)).
- A manual `rauc install` has no trial, as before.
- After a return, the other slot holds the bad version until the next update. The device has one good slot in that time.
- A release on GitHub can be a source when it has the two files with these names, and when the image has the release key.
- A device with no key in `/userdata/etc/ssh/authorized_keys` has no login over the network. A full flash removes the key,
  because `update.img` has a new `userdata` partition. The person must then run the tool again.
- A person with the USB-C cable can control the device.

## Evidence

- `tools/tests/test_skellyvision_update.py` tests the service and the server with a simulated clock, RAUC and bridge, on
  Linux and Windows.
- The programs of the image `0.1.0+ge06b12e` ran in an emulator (qemu-user): Python 3.12 ran the service, and `sshd -T`
  with the options of the script showed no login with a password.
- The kernel of the image has the iptables filter. The rule file loads with iptables on a Linux computer.
- One run of each test on an Aura, 2026-12-29 and 2026-12-30, on a direct cable to a Windows computer. Three cameras
  streamed. The commands were `tools/serve_updates.py --folder <builds>` and `skellyvision-update now`.
  - Good update, from `0.1.0+g9b5daa9` to a later build: 1 minute, with 7 s for the download of 96 MB.
  - With a receiver in control: refused, with no download, and the stream continued.
  - A build with a bridge that does not start: the old version ran again after 6 minutes. The next automatic look did not
    install that build again.
  - A build with a syntax error in `skellyvision-update`: the watchdog reset the board about each 10.5 minutes. After 6
    starts, U-Boot started the old version, 64 minutes after the command.
  - SSH refused a password and an unknown key. adb worked over USB-C, and its network port was closed.
    `tools/add_ssh_key.py` found the key that was there. It did not write a key on a device in this test.

## Alternatives rejected

- **A fixed address or name of the computer.** Both networks can change the address, and the image has no mDNS.
- **The computer pushes the update.** It must then have access to each device, and a release on GitHub cannot do this.
- **Mark the slot good when the start-up is complete.** A version with a broken bridge then stays.
- **The commit time in place of the build time.** A build of a merged branch can have an earlier commit time.

## Open work

- The tests on a device: [`open-work.md`](../open-work.md#luckfox-aura-image).
