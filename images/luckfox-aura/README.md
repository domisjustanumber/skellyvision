# SkellyVision eMMC image for the LuckFox Aura

The CI job `aura` of [`binaries.yml`](../../.github/workflows/binaries.yml) builds this image from
the LuckFox Aura SDK (Buildroot). Decision:
[ADR-S83C](../../decisions/entries/S83C-luckfox-aura-emmc-image-with-ab-slots.md). The job and a build
on your computer run the same tool, `tools/build_aura_image.py`.

The job makes two files:

- `gige-bridge-<label>-luckfox-aura-emmc.zip` holds `update.img`, the full eMMC image, for the
  first install.
- `gige-bridge-<label>-luckfox-aura-emmc.raucb` is the signed RAUC bundle that updates a device
  that already has the image.

## Build the image on your computer

The CI job runs only on `main`, on a version tag and by hand
([ADR-K9QQ](../../decisions/entries/K9QQ-ci-builds-and-tag-releases-of-the-programs.md)). For all other
builds, use a Linux x86_64 computer with these:

- Docker, with your user in the group `docker`;
- 60 GB of free space;
- git, OpenSSL and Python 3.11 or newer.

Docker containers hold all other build tools, also Rust. For a Windows computer, see
[Build on Windows](#build-on-windows).

Run this command in the repository. The work folder must be outside the repository:

```sh
python3 tools/build_aura_image.py --work ../aura-build
```

- The files are in `../aura-build/out/<label>`: `update.img` for the first install, `bundle.raucb` for an
  update, and `SHA256SUMS`.
- The first build downloads the SDK and makes all parts. It takes hours on some computers.
- A later build makes only the parts whose files changed. When only the program or the overlay changed, it
  takes approximately one minute.
- `--full` makes all parts again. It does not delete files of an earlier build. After you remove a package
  from `buildroot.config`, use a new work folder.
- The logs are in `../aura-build/logs`.
- The first build makes development [signing keys](#signing-keys) in `../aura-build/keys`. Keep this folder. A
  device takes a bundle only when its image has the root of that bundle. `--keys` uses the `key.pem`,
  `cert.pem` and `root.pem` of another folder.
- `--label` sets the label. Without it, the label is the version and the commit.
- A label that ends with `.dirty` shows that the repository had changes that were not committed.

### Build on Windows

You need Docker Desktop with Linux containers, Git for Windows and 60 GB of free space for Docker. A Linux
system in WSL is not necessary. The first build took 53 minutes on one Windows 11 computer with 28 CPUs
([ADR-78A4](../../decisions/entries/78A4-the-aura-image-builds-on-windows.md)).

1. Clone the repository.
2. In the Command Prompt or in PowerShell, run this command in the repository:

   ```bat
   tools\build-aura-image.cmd
   ```

- The files are in the folder `aura-out` next to the repository.
- The build uses the files of the last commit. It does not use changes that are not committed.
- The signing keys are in `aura-out\keys`. To use the keys of another computer, put its `key.pem`, `cert.pem`
  and `root.pem` there before the build. A folder with no `root.pem` also works: then the device trusts
  `cert.pem`. Keep this folder private.
- The Docker volume `aura-build` keeps the SDK and the parts for the next build. To start from nothing, run
  `docker volume rm aura-build`.
- `tools\build-aura-image.cmd --full` makes all parts again.
- The container of this command can control Docker on the computer, because it starts the other containers.
- For the first install, use RKDevTool with `update.img`.

## What the image has

- A Buildroot system. `board.mk` has its version, which is newer than the one of the LuckFox SDK
  ([ADR-A316](../../decisions/entries/A316-the-aura-image-has-its-own-buildroot-version.md)). It has these changes:
  - The root file system is read-only squashfs.
  - RAUC updates the system.
  - The program `gige-bridge` is in `/usr/bin`. The image starts it
    ([section Start the bridge](#start-the-bridge)).
  - The demo camera program `rkipc` of LuckFox does not start, because it takes the CSI cameras.
- Only the parts of the SDK that the bridge needs, and that have a licence
  ([ADR-QVN7](../../decisions/entries/QVN7-the-user-adds-the-parts-with-no-licence.md)). The file `oem-files.txt`
  lists the files of the folder `/oem`, and `leave-out.sh` removes the others. The file `sdk-files.txt` lists the
  other files of the SDK that the image has. All other programs and libraries come from Buildroot. The MIT licence of this repository
  covers only the code of this repository. Each other part keeps its own licence.
- The kernel has an OV9281 camera on each of the two CSI connectors.
- The kernel has traffic control and the fq qdisc, for packet pacing
  ([section Packet pacing](#packet-pacing)).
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

## Start the bridge

The start-up script `S60gige-bridge` starts the bridge. A new device needs no login and no config: connect
the cameras, the Ethernet cable and the supply. The default config `/usr/share/gige-bridge/default.toml` has
these channels ([ADR-4W2G](../../decisions/entries/4W2G-a-new-aura-streams-with-no-login.md)):

| Channel | Camera |
|---|---|
| 0 | An OV9281 on `CSI0` |
| 1 | An OV9281 on `CSI1` |
| 2, 3 | A USB camera on any port |

- A channel with no camera has the `BridgeCameraStatus` `Absent`.
- A CSI camera that you connect while the device is on appears after a restart.
- The bridge runs as the user `gige-bridge`, not as `root`. It can write only in `/userdata/gige-bridge`.
- The file `/userdata/gige-bridge/usb-cameras.json` holds which USB camera has which channel. To start again with the
  channels, delete it and restart the bridge.
- To use a different config, for example for three USB cameras, make `/userdata/bridge.toml`. It replaces
  the default config as a whole:

```sh
cp /usr/share/gige-bridge/default.toml /userdata/bridge.toml
/etc/init.d/S60gige-bridge restart
```

- A problem in this file stops only the camera that it is about. The log and the feature `BridgeConfigProblems` tell what
  the problem is.
- To stop the bridge until the next start of the device, run `/etc/init.d/S60gige-bridge stop`.
- The script starts the bridge again 5 s after it stops with an error.
- The log of the bridge is in `/var/log/messages`.
- Before you disconnect the supply, use `halt`. After `poweroff`, the board starts again immediately
  ([ADR-T4K2](../../decisions/entries/T4K2-the-aura-starts-again-after-poweroff.md)).
- The CSI cameras have fixed names: `/dev/csi0-video` and `/dev/csi0-sensor`, `/dev/csi1-video` and
  `/dev/csi1-sensor`. The path for a colour camera on `CSI1` is `/dev/csi1-isp`.
- The default config takes an OV9281 on `CSI1`. For a Raspberry Pi Camera Module 2 (IMX219) on `CSI1`, use a
  `/userdata/bridge.toml` with this block for channel 1:

```toml
[[camera]]
channel = 1
csi_video = "/dev/csi1-isp"
csi_subdev = "/dev/csi1-sensor"
pixel_format = "YCbCr420_8_YY_CbCr_Semiplanar"
width = 1920
height = 1080
fps = 30
exposure_us = 10000
# The white balance is manual. These values are for light of 4600 K.
white_balance_red = 1.65
white_balance_blue = 1.49
```

- The IMX219 has a rolling shutter. Do not use it for motion capture.

## Wi-Fi

The image has the drivers of the Wi-Fi chip, but not its firmware. No licence was found that permits a copy of
it. Without the firmware, Wi-Fi is off. The image has no Bluetooth. To turn Wi-Fi on:

1. Get the SDK of the Aura from LuckFox. Read its terms.
2. Copy the files of its folder `sysdrv/drv_ko/wifi/vs6621/firmware/SDIO-Firmware` to `/userdata/firmware` on the
   device, for example with `scp`.
3. Write the name and the password of your network in `/userdata/wpa_supplicant.conf`.
4. Restart the device.

- An update keeps these files. Do not share an image or a copy of the data partition that has them.
- The driver stops the kernel when a file has a fault. The next start then has no Wi-Fi, and the start after
  that one tries again. To stop this, delete the folder `/userdata/firmware`.
- The messages are in `/var/log/messages`, with the name `wifi`.
- Use the Ethernet cable for the streams.

## Sensors of the board

The bridge shows the temperature of the chip as `DeviceTemperature`, and the voltages of the 8 analogue inputs as
`BridgeAnalogInputVoltage`, with `BridgeAnalogInputSelector`
([ADR-R3P5](../../decisions/entries/R3P5-the-bridge-shows-the-sensors-of-the-board.md)).

- Input 0 is the key `Home` of the board. An input with no wire has no useful value.
- An input takes 0 V to 1.8 V. Do not connect a higher voltage.
- The board has no sensor of motion, light or humidity.

## Packet pacing

The bridge spreads the packets of each frame over the frame interval. The kernel does this when the
Ethernet interface has the fq qdisc. Without fq, the bridge does it in userspace.

- `kernel.config` sets `CONFIG_NET_SCHED` and `CONFIG_NET_SCH_FQ`. The LuckFox kernel does not have
  them.
- The start-up script `S45fq-pacing` sets fq on each interface with a name that starts with `eth` or
  `en`. When it cannot, it writes a message and the start-up continues.
- The script sets `flow_limit 10000`. The default of fq is 100 packets for each stream. fq drops the
  packets above that number, and the bridge gets no error.
- The script and the bridge use the program `/sbin/tc` of iproute2.
- The bridge reads the qdisc one time, at its start. A script that starts the bridge must have a
  number above 45.

After the build, the tool compares the kernel, Buildroot and U-Boot settings of this folder with the final
`.config` of each. A lost kernel or Buildroot setting stops the build. A lost U-Boot setting gives a
warning.

The tool also compares the root file system of the image with the folder `overlay`. A file that the SDK
replaced, or a file that root does not own, stops the build.

The image must have the label, the program and the certificate of this build. If one is different, the build
stops. A device with another certificate refuses the bundle.

## Clock sync

- The start-up script `S46ethernet-latency` sets the receive delay of the Ethernet driver to 33 µs with
  `ethtool`. The LuckFox value is 327 µs, and it makes the timestamp latch of the receiver less accurate
  ([ADR-XH7J](../../decisions/entries/XH7J-receive-delay-of-the-aura-ethernet-driver.md)).
- The image has the PTP programs of linuxptp. They do not start by themselves.

## Power loss

The device can lose power at any time:

- The root file system is read-only, so a power loss cannot damage it.
- An update writes only the slot that is not in use. If the power goes off during the write, the
  device boots the old slot again.
- U-Boot changes to the new slot only after RAUC writes all of it and checks its signature.
- U-Boot counts the boot attempts of a new slot. The start-up script `S98rauc-mark-good` marks the
  slot as good. If the slot does not get to that script in 7 boot attempts, U-Boot boots the other
  slot.
- The hardware watchdog resets a board that hangs. `S03watchdog` feeds it. When the start-up does not get
  to `S98rauc-mark-good` in 120 s, the feeding stops, and U-Boot counts a failed start. While an update is on
  trial, `skellyvision-update` marks the slot, and the limit is 600 s.
- At each start, the start-up checks the data partition with `e2fsck`. If it cannot mount the
  partition, it formats the partition.

## First install

1. Unzip the `.zip` file.
2. Put the Aura in Maskrom or Loader mode. The LuckFox Aura documents tell how.
3. Write `update.img` with RKDevTool (Windows) or `upgrade_tool` (Linux), as for a LuckFox image.

The image starts in slot A. For a login over SSH, give the device your key
([section Access over the network](#access-over-the-network)). The bridge needs no login.

`update.img` also has a new data partition, so this install removes the SSH keys, the config and the Wi-Fi settings of the
device.

## Update

The device finds, installs and tests a new version by itself
([ADR-GMB2](../../decisions/entries/GMB2-the-aura-installs-its-own-updates.md)). It looks 10 minutes after its start and
then each day. It installs an update when no receiver had control of the bridge for 30 minutes. The new version must
send frames from the same cameras. If it does not do this in 5 minutes, the device goes back to the old version, and it
does not try that build again. Then it copies the old version to the other slot, so that it has two good versions again
([ADR-D6VP](../../decisions/entries/D6VP-the-aura-fills-a-slot-with-no-good-version.md)).

On the device:

| Command | Result |
|---|---|
| `skellyvision-update status` | Shows the version, the state and the last failure |
| `skellyvision-update now` | Looks now and installs at once, but not while a receiver has control. It also tries a failed build again. |
| `touch /userdata/update/off` | Turns the automatic updates off. Delete the file to turn them on. |
| `echo https://<address> >/userdata/update/source` | Gets the updates from a web address with the files `update.json` and `bundle.raucb`. Delete the file to use the source of the image. |

The log is in `/var/log/messages`.

### Updates from your computer

The source of the image is `local`: a computer on the same network, or on the direct cable. Each local build has the
files that a device needs.

1. Build the image ([section Build on Windows](#build-on-windows)).
2. Permit port 8477 in the firewall of the computer. On Windows, run these commands one time in PowerShell as
   administrator. They permit only devices of the same network:

   ```powershell
   New-NetFirewallRule -DisplayName "SkellyVision updates (TCP)" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 8477 -RemoteAddress LocalSubnet
   New-NetFirewallRule -DisplayName "SkellyVision updates (UDP)" -Direction Inbound -Action Allow -Protocol UDP -LocalPort 8477 -RemoteAddress LocalSubnet
   ```

3. In the repository, run `uv run --no-sync python tools/serve_updates.py`. It gives the newest build of `aura-out` to
   each device that asks, and no other file.

Do not stop the server until the device has the new version and `skellyvision-update status` shows no trial. The device
takes only a bundle that the key of its image signed.

### Update by hand

A device with no update service needs this step one time. This way has no trial. Copy the bundle to the device, then
install it:

```sh
rauc install /userdata/gige-bridge-<label>-luckfox-aura-emmc.raucb
reboot
```

`rauc status` shows the slots and the slot that is in use.

## Access over the network

- SSH takes a key only, also on a device with an older `sshd_config`. The image has no key, so a new device takes no SSH
  login.
- adb works over the USB-C cable only. It has no password.

To give the device your key, on your computer:

1. Install adb, the program of Google for the USB-C cable. On Windows: `winget install --id Google.PlatformTools` (8 MB).
   Then open a new terminal.
2. Connect the USB-C cable, and wait until the device started.
3. In the repository, run this command with your public key:

   ```sh
   uv run --no-sync python tools/add_ssh_key.py ~/.ssh/id_ed25519.pub
   ```

The key is in `/userdata/etc/ssh/authorized_keys`. An update keeps it. After a first install or when the key is lost, run the
command again.

A first install also gives the device a new host key. Then `ssh` shows `REMOTE HOST IDENTIFICATION HAS CHANGED`. This is
normal after a first install only. Remove the old host key, then connect again:

```sh
ssh-keygen -R <address of the device>
```

## Signing keys

There are two levels of keys ([ADR-9PHF](../../decisions/entries/9PHF-two-levels-of-keys-sign-the-aura-updates.md)):

- The root. Each device trusts the root of its image, `/etc/rauc/keyring.pem`. The private key of the root is
  only in a password manager.
- The signing key, with a certificate that the root signed. It signs the bundles. You can replace it with no
  change on the devices.

When the repository has the secrets `AURA_RAUC_KEY`, `AURA_RAUC_CERT` and `AURA_RAUC_ROOT`, the job signs with
them. When it has none of them, the job makes development keys for each run and does not keep them. A device
with the image of one run accepts only the bundle of the same run. A release with no secrets stops.

### Make the release keys

Do this one time, on your own computer, before the first device gets a release. You need the GitHub program
`gh`, with your login.

1. In the repository, run this command:

   ```sh
   uv run python tools/make_signing_keys.py ../aura-release-keys --github
   ```

2. Save the file `root-private.pem` in your password manager.
3. Delete the folder `aura-release-keys`.

CAUTION: Do not lose the root, and do not give it to a person or a service. When it is lost, you cannot
replace the signing key. When it is stolen, the thief can sign an update for each device.

### Replace the signing key

1. Put `root-private.pem` from the password manager in a new empty folder outside the repository.
2. Run `tools/make_signing_keys.py` with that folder and `--github`. The next bundle has the new key.
3. Delete the folder.

When the old key is stolen, a device still accepts it. The next image must then also refuse it: put a
certificate revocation list of the root in the keyring file, and set `check-crl=true` in `system.conf`.

### Change the root of a device

A device takes a bundle of another root only when a key that it trusts signs that bundle. Sign the new bundle
again with the old key, with the `rauc` program of the SDK. The image in the bundle has the new root, and the
next bundle needs no such step. The bundle must be on a Linux file system, and not in a folder of Windows.
After that, change `sha256` and `size` in `update.json`.

```sh
rauc resign --cert <old cert.pem> --key <old key.pem> --signing-keyring <old root> \
  --keyring <new root.pem> bundle.raucb moved.raucb
```

## SDK source

The job downloads `Luckfox_Aura_SDK_202611.tar.gz` from Google Drive and checks its SHA-256. The
repository variable `AURA_SDK_DRIVE_ID` can set the Drive file. The job keeps the SDK in the
Actions cache, so it downloads the SDK only when the cache does not have it.

## Check on the hardware

The CI build does not test the image on an Aura. Check these items on the first device:

- The device boots from slot A, and `rauc status` shows A as booted and good.
- `rauc install` of a bundle, then a reboot, boots slot B.
- A slot that does not start falls back to the other slot after 6 starts.
- The LuckFox start-up scripts do not write to the read-only root file system.
- `/dev/watchdog` is there. After `kill -9` of the process in `/run/watchdog.pid`, the board starts again
  in less than a minute. After `halt`, it stays stopped.
- `tc qdisc show dev eth0` shows `qdisc fq` and `flow_limit 10000p`. `gige-bridge check-net -i eth0`
  shows `qdisc: fq (kernel pacing available)`.
- While the bridge streams large frames, `tc -s qdisc show dev eth0` shows no `flows_plimit` drops.
- With no `/userdata/bridge.toml`, both CSI cameras and a USB camera stream after a start with no manual
  step. The board also starts with one CSI camera or none.
- `lsmod` shows `kmpp`. With no `/userdata/firmware`, it shows no Wi-Fi module, and the board does not start
  again by itself.
- With the firmware in `/userdata/firmware`, `iw dev wlan0 scan` finds networks.
- SSH works, and its host keys stay the same after an update.
- The root password is the LuckFox default. SSH does not take it.
- `ssh -o PubkeyAuthentication=no` gets no password question. `adb connect <address>` gets no answer, and adb over the
  USB-C cable works. `iptables -S INPUT` shows the rule for port 5555.
- A new build comes to the device by itself, and `skellyvision-update status` shows no trial after it.
- A build whose bridge does not start goes back to the old version. `skellyvision-update status` shows the failure.
- `skellyvision-update now` installs nothing while a receiver has control.
