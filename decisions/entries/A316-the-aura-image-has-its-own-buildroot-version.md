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

## Reason

- The SDK of LuckFox is the newest one, and it has Buildroot 2025.02.6.
- The SDK added its own old files after Buildroot. Its folder `/lib` comes before `/usr/lib` in the search for a
  library. So the programs of the image used zlib 1.2.11 of the SDK, not the zlib of Buildroot. The image also had
  OpenSSL 1.1 and `wpa_supplicant` 2.6 of the SDK. An update of Buildroot alone does not correct this.
- A list of files that stay is safer than a list of files that go: a new SDK cannot add a file with no decision.
- A program that is not there needs no security fix.

## Consequences

- The image has no debugger, no `curl`, no `rsync`, no `git` and no FFmpeg. BusyBox has `wget`.
- The image does not mount a USB disk or an SD card by itself.
- The adb program is still the one of the SDK.
- The kernel, U-Boot and the encoder library still come from the SDK.

## Alternatives rejected

- Buildroot 2025.02.21, the long-term version. It has the fixes for OpenSSL and curl also, but older versions of
  OpenSSH, RAUC and Python. The step from it to 2027.02 is larger.
- Delete the old files one by one in `leave-out.sh`. The list was long, and it was not complete.
