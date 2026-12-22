# S83C — CI builds a LuckFox Aura eMMC image with A/B slots and RAUC updates

**Status:** accepted, 2026-12-22 (user, after the tests on the board). It is not absorbed: no normative
document covers the image of the Aura.

## Decision

1. The job `aura` of `.github/workflows/binaries.yml` builds an eMMC image of the LuckFox Aura from
   the LuckFox Aura SDK (Buildroot) and the aarch64 `gige-bridge` of the same run. It runs on a
   tag, on a manual run, and when a push to `main` changes `images/luckfox-aura/`, `kernel/`,
   `tools/aura_image.py`, `tools/fetch_drive_file.py` or `binaries.yml`.
2. **Files.** The job gives `gige-bridge-<label>-luckfox-aura-emmc.zip` (the full `update.img`) and
   `gige-bridge-<label>-luckfox-aura-emmc.raucb` (a signed RAUC bundle). `SHA256SUMS` lists them
   and a tag release holds them.
3. **Layout.** The eMMC keeps the LuckFox `env`, `idblock` and `uboot`, then `misc`, two kernel
   slots, two root slots and a `userdata` partition with the rest. Each root slot is read-only
   squashfs. Only `userdata` is written in use. The layout is in
   [`images/luckfox-aura/README.md`](../../images/luckfox-aura/README.md).
4. **Boot counting.** U-Boot uses its Android A/B code (`CONFIG_ANDROID_AB`) with the A/B state in
   `misc`. It sets `root=` to the slot that it boots and falls back to the other slot after 7 boots
   that do not mark the slot good. The RAUC custom back end
   `/usr/lib/rauc/rockchip-ab` reads and writes that state. The start-up script
   `S98rauc-mark-good` marks the slot good.
5. **Updates.** RAUC writes the slot that is not in use. One bundle holds the kernel and the root
   file system, with the program in the root file system. RAUC does not update U-Boot. It checks the
   certificate against the signing time of the bundle, not against the clock of the board. It mounts
   the bundle in `/run`.
6. **Signing.** The secrets `AURA_RAUC_KEY` and `AURA_RAUC_CERT` give the bundle key and the
   certificate that goes into the image. Without them, the job makes a development key for each run
   and keeps it in the runner only. No private key goes into the repository.
7. **SDK.** The job downloads `Luckfox_Aura_SDK_202611.tar.gz` from Google Drive with
   `tools/fetch_drive_file.py`, checks the SHA-256 that LuckFox publishes, and keeps it in the
   Actions cache. The repository variable `AURA_SDK_DRIVE_ID` can set the Drive file.

## Reason

- With no time server, the date of the board is 2021. RAUC then refused a bundle with the message
  "certificate is not yet valid".
- The user, in words: "add a BuildRoot image for a LuckFox Aura as a build binary", then "Add A/B
  to the build".
- A deployed device loses power with no shutdown. A read-only root and an update to the other slot
  keep the device bootable after a power loss at any time.
- The partition layout is hard to change after devices go out, so the first image has A/B.
- The Rockchip U-Boot of the SDK already has A/B boot counting. The RAUC back end uses it, so the
  image needs no U-Boot script of its own.
- Google Drive limits the downloads of a public file. The cache and a copy of the file keep the
  build working.

## Consequences

- The image job takes approximately one hour with its cache, and more without it. It does not run
  on each push. For a branch, build the image on a computer.
- The SDK steps run in an Ubuntu 22.04 container, because the SDK needs Python 2 and the tools of
  its Quick Start list. The build script of the SDK thinks that a value of `n` is on, so the board
  config leaves a switch empty to set it off.
- A device accepts only bundles signed by the key of its image. A device from a run with a
  development key cannot take a later bundle.
- The image starts `gige-bridge` when it has a config file
  ([ADR-VC49](VC49-csi-cameras-and-bridge-start-in-the-aura-image.md)).

## Evidence

- Code facts, Rockchip U-Boot (`next-dev`): `common/android_ab.c` `ab_decrease_tries` lowers the
  tries of a slot that is not marked successful at each boot. `AvbABData` is at offset 2048 of
  `misc`, with the slot data at bytes 8 and 12 and a big-endian CRC32 at byte 28.
- `tools/tests/test_aura_image.py` runs the back end on a test `misc` file under `sh` and `bash`,
  and under BusyBox when it is installed.
- CI, Binaries run 49614486727 at commit `35d87cc` (2026-12-15): the job made a 147 MB `update.img`
  with the A/B partition table, and a `verity` RAUC bundle that `rauc info` verified against the
  development certificate. This run did not test the image on a device.
- The board, 2026-12-22, one run: `rauc install` of the bundle of commit `8f6ad63` in slot A, with the
  two settings above put over `system.conf` by hand. The board started from slot B 12 s after the
  restart command. RAUC showed B as booted and good, and `userdata` kept its files.
- The board, 2026-12-22, one run of the fall-back: the first 4 KiB of `system_a` were set to zero and A
  was made the primary slot. The board started A again and again with no help. After 63 s it ran from
  slot B, the tries of A were 0, and RAUC showed A as bad and B as good. A new `rauc install` repaired
  A, and the board then started from A. This run had a kernel that panics when it finds no root. A
  kernel that hangs with no panic was not tested.

## Alternatives rejected

- **SWUpdate.** More to configure, and the GPL licence. It is worth it only for a local upload page.
- **Mender.** It needs a server, and its Buildroot support trails its Yocto support.
- **Debian.** A read-write root and a package manager do not suit a device that loses power with
  no shutdown.
- **A separate partition for the program.** One bundle for each release tells what each device
  runs.
- **U-Boot `bootcount` with a boot script.** The Rockchip A/B code already does the count.

## Open work

See [open-work.md](../open-work.md).
