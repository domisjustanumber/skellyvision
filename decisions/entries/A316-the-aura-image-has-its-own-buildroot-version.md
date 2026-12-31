# A316 — The Aura image has its own Buildroot version, and takes only listed files from the SDK

**Status:** accepted, 2026-12-30 (user: the newest versions on the Aura, Buildroot 2026.11 first and then the
long-term version 2027.02, and fewer programs. The details are of the implementation).

## Decision

1. `images/luckfox-aura/board.mk` sets the Buildroot version. `tools/build_aura_image.py` holds the SHA-256 of its
   archive, downloads it and puts it in the SDK. The version is now 2026.11.
2. The next version is 2027.02, the long-term version. Buildroot 2026.11 gets fixes for approximately 3 months only.
3. The root file system is the one that Buildroot makes. From the SDK it takes only the files of `sdk-files.txt`. The
   files of `/oem` stay as in [ADR-QVN7](QVN7-the-user-adds-the-parts-with-no-licence.md).
4. The image does not take the BusyBox and the C library of the LuckFox overlay.
5. `buildroot.config` turns off the packages of the LuckFox list that the bridge does not need, for example Bluetooth,
   the hotspot programs, FFmpeg, git and the Python libraries. A new package needs a use.
6. `wpa_supplicant`, `v4l2-ctl` and the ext4 tools come from Buildroot.
7. An empty udev rule in the overlay keeps the interface name `eth0`. The udev of the new Buildroot gives other names.
8. A change of `buildroot.config`, `busybox.fragment` or `users.txt` builds the root file system from the start.

## Reason

- The SDK of LuckFox is the newest one, and it has Buildroot 2025.02.6.
- The SDK added its own old files after Buildroot. Its folder `/lib` comes before `/usr/lib` in the search for a
  library. So the programs of the image used zlib 1.2.11 of the SDK, not the zlib of Buildroot. The image also had
  OpenSSL 1.1 and `wpa_supplicant` 2.6 of the SDK. An update of Buildroot alone does not correct this.
- A list of files that stay is safer than a list of files that go: a new SDK cannot add a file with no decision.
- A program that is not there needs no security fix.

## Evidence

Measured on 2026-12-30 on a LuckFox Aura with the image `0.1.0+ga2f1c7c` (Buildroot 2026.11, kernel and encoder library
of the SDK). The update file is 49 MB. It was 96 MB before.

- The image `0.1.0+gf60b029` did not have the rule of step 7. The Ethernet port got a different name, and the bridge
  did not start. The updater went back to the image before it after 5 minutes.
- The image `0.1.0+ga2f1c7c` came through the updater in 46 s, and its trial passed. SSH took the key and refused a
  password.
- Two CSI cameras with H.264 (OV9281 at 120 fps, IMX219 at 30 fps) and a USB camera (120 fps) streamed for one hour to
  `4NGP-stream-receive.py`: 971 691 frames. The Aura dropped no frame. The receiver dropped 661 frames, while the
  computer did builds. The temperature at the end was 59 °C. One run.
- In a run of 25 s before it, the Aura dropped 12 frames of the USB camera. A run of 25 s after that had no such loss.

## Consequences

- The image has no debugger, no `curl`, no `rsync`, no `git` and no FFmpeg. BusyBox has `wget`.
- The image does not mount a USB disk or an SD card by itself.
- The adb program is still the one of the SDK.
- The kernel, U-Boot and the encoder library still come from the SDK.

## Alternatives rejected

- Buildroot 2025.02.21, the long-term version. It has the fixes for OpenSSL and curl also, but older versions of
  OpenSSH, RAUC and Python. The step from it to 2027.02 is larger.
- Delete the old files one by one in `leave-out.sh`. The list was long, and it was not complete.
