# QVN7 — The Aura image has no part without a licence, and the user can add the Wi-Fi firmware

**Status:** accepted, 2026-12-28 (user). It supersedes
[ADR-613B](613B-licences-of-the-aura-image-and-the-programs.md). It is not absorbed: no normative document
covers the image of the Aura.

## Decision

1. Each program archive and the zip of the Aura image hold the licence texts of what is in the program:
   `CRATE-LICENSES.txt` from `tools/crate_licences.py`, `COPYRIGHT-library.html` of the Rust standard
   library, and `viva-genicam-MIT.txt`.
2. The folder `/oem` of the image holds only the files of `images/luckfox-aura/oem-files.txt`: the library
   `librockchip_mpp`, the module `kmpp.ko`, and the open drivers of the Wi-Fi and Bluetooth chip. The script
   `leave-out.sh` removes all other files in each build. It also removes the Wi-Fi program of Rockchip and the
   test files of the SDK. `tools/build_aura_image.py` stops when the image has another file.
3. A release of the image comes with its source: a file with the output of `make legal-info` of
   Buildroot, and the source of the kernel, U-Boot, `kmpp.ko` and the Wi-Fi and Bluetooth drivers, with the
   changes of this repository.
4. The image has no firmware for the Wi-Fi and Bluetooth chip. A user can put the firmware in
   `/userdata/firmware`. Then `S21appinit` loads the drivers, and starts `wpa_supplicant` when
   `/userdata/wpa_supplicant.conf` is there. An update keeps these files.
5. `S21appinit` loads the Wi-Fi driver only when the firmware files are there. When the kernel stops while the
   driver loads, the next start does not load it.
6. The project does not host or link a copy of a part with no licence. The user gets it from its owner or from
   the SDK of the board. This rule also applies to a later use of the AI chip, whose library
   `librknnrt.so` is not in the image.

## Reason

- A public image is a copy of each part in it. Some parts have no text that permits a copy, or a text that
  does not permit it. A licence of this repository cannot give that permission.
- The user wants Wi-Fi as an option. The drivers are open. Only the firmware is not.
- A list of the files that stay is safer than a list of the files that go: a new SDK can add parts.
- With no firmware, or with a file that has a fault, the driver can stop the kernel. Without rule 5 the board
  could start again and again.
- This is a reading of the licence files by an agent. It is not legal advice.

## Evidence

The SDK `Luckfox_Aura_SDK_202611` and one image of it, read on 2026-12-27 and 2026-12-28. The evidence of
[ADR-613B](613B-licences-of-the-aura-image-and-the-programs.md) stays correct, with these changes:

- The headers of `librknnrt.so` and `librockiva.so` in the SDK say "confidential", and that no part can be
  copied without the written permission of Rockchip.
- The Source Han Sans fonts have a licence. The font files name the SIL Open Font License 1.1.
- The `prerecord` library is in the SDK, but it was not in the image.
- `librksysutils` and `rkwifi_server` have no licence file.
- The SDK holds no licence file for the firmware `SWT6621S_*.bin` of SeekWave. Its drivers have the tag
  `GPL-2.0`.
- No program of the image outside `/oem` needs a library of `/oem` (`readelf -d` on each program).

## Alternatives rejected

- An exception in the licence of this repository: it covers only the code of this repository.
- A download at the first start: the user must accept the terms of the owner, a device can have no internet
  connection, and no public source of SeekWave for the firmware was found.
- The LuckFox script `insmod_ko.sh`: it has no licence text, and it loads mostly drivers that the kernel
  already has or that the image does not need.

## Open work

See [open-work.md](../open-work.md).
