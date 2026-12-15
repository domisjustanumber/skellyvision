# SkellyVision eMMC image for the LuckFox Aura

The CI job `aura` of [`binaries.yml`](../../.github/workflows/binaries.yml) builds this image from
the LuckFox Aura SDK (Buildroot). Decision:
[ADR-S83C](../../decisions/entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md).

The job makes two files:

- `gige-bridge-<label>-luckfox-aura-emmc.zip` holds `update.img`, the full eMMC image, for the
  first install.
- `gige-bridge-<label>-luckfox-aura-emmc.raucb` is the signed RAUC bundle that updates a device
  that already has the image.

## What the image has

- The Buildroot system of LuckFox, with these changes:
  - The root file system is read-only squashfs.
  - RAUC updates the system.
  - The program `gige-bridge` is in `/usr/bin`. The image does not start it yet.
- Two slots, A and B. Each slot has a kernel partition (`boot_a`, `boot_b`) and a root partition
  (`system_a`, `system_b`). An update writes the slot that is not in use.
- A data partition, `userdata`, mounted on `/userdata`. It holds the RAUC state and the SSH host
  keys. An update does not change it.

The eMMC partitions, in sequence:

| Partition | Size | Contents |
|---|---|---|
| `env`, `idblock`, `uboot` | from LuckFox | U-Boot and its settings. An update does not change them. |
| `misc` | 1 MiB | The A/B state of U-Boot |
| `boot_a`, `boot_b` | 64 MiB each | Kernel and device tree |
| `system_a`, `system_b` | 1536 MiB each | Root file system |
| `userdata` | the rest | Data (ext4) |

## Power loss

The device can lose power at any time:

- The root file system is read-only, so a power loss cannot damage it.
- An update writes only the slot that is not in use. If the power goes off during the write, the
  device boots the old slot again.
- U-Boot changes to the new slot only after RAUC writes all of it and checks its signature.
- U-Boot counts the boot attempts of a new slot. The start-up script `S98rauc-mark-good` marks the
  slot as good. If the slot does not get to that script in 7 boot attempts, U-Boot boots the other
  slot.
- At each start, the start-up checks the data partition with `e2fsck`. If it cannot mount the
  partition, it formats the partition.

## First install

1. Unzip the `.zip` file.
2. Put the Aura in Maskrom or Loader mode. The LuckFox Aura documents tell how.
3. Write `update.img` with RKDevTool (Windows) or `upgrade_tool` (Linux), as for a LuckFox image.

The image starts in slot A.

## Update

Copy the bundle to the device, then install it:

```sh
rauc install /userdata/gige-bridge-<label>-luckfox-aura-emmc.raucb
reboot
```

`rauc status` shows the slots and the slot that is in use. A service that gets new bundles from the
GitHub releases is open work.

## Signing key

RAUC installs only a bundle that a key of `/etc/rauc/keyring.pem` signed.

- When the repository has the secrets `AURA_RAUC_KEY` (the private key, PEM) and `AURA_RAUC_CERT`
  (the certificate, PEM), the job signs with them, and puts the certificate in the image.
- When it does not have them, the job makes a development key for each run. A device with the image
  of one run accepts only the bundle of the same run. The job does not keep this key.

To make the release key, on your own computer:

```sh
openssl req -x509 -newkey rsa:4096 -nodes -days 3650 \
  -subj "/O=SkellyVision/CN=SkellyVision release" \
  -keyout rauc-key.pem -out rauc-cert.pem
```

Put the contents of `rauc-key.pem` in the secret `AURA_RAUC_KEY`, and the contents of
`rauc-cert.pem` in the secret `AURA_RAUC_CERT`. Keep `rauc-key.pem` in a safe place, and do not put
it in the repository. A device accepts only bundles that the key of its image signed, so install the
first image with the release key before the devices go out.

## SDK source

The job downloads `Luckfox_Aura_SDK_202611.tar.gz` from Google Drive and checks its SHA-256. The
repository variable `AURA_SDK_DRIVE_ID` can set the Drive file. The job keeps the SDK in the
Actions cache, so it downloads the SDK only when the cache does not have it.

## Check on the hardware

The CI build does not test the image on an Aura. Check these items on the first device:

- The device boots from slot A, and `rauc status` shows A as booted and good.
- `rauc install` of a bundle, then a reboot, boots slot B.
- A slot that does not start falls back to the other slot after 7 boots.
- The LuckFox start-up scripts do not write to the read-only root file system.
- SSH works, and its host keys stay the same after an update.
- The root password is the LuckFox default. Set a new one before the devices go out.
