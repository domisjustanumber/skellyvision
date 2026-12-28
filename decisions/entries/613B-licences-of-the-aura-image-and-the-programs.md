# 613B — Licences of the Aura image and of the programs, before the first release

**Status:** superseded by [QVN7](QVN7-the-user-adds-the-parts-with-no-licence.md), 2026-12-28. It was accepted on
2026-12-27 (user; rule 1 is built, rules 2 to 4 are open work).

## Decision

1. Each program archive and the zip of the Aura image hold the licence texts of what is in the program:
   `CRATE-LICENSES.txt` from `tools/crate_licences.py`, `COPYRIGHT-library.html` of the Rust standard
   library, and `viva-genicam-MIT.txt`.
2. The Aura image holds no Rockchip part that the bridge does not need. The build leaves out the demo
   programs (`rkipc`, `rkai`, `uvc_app_tiny`), the test programs, the web page, the AI, audio and image
   libraries, the fonts, the camera tuning files, and the modules `rockit*.ko` and `kmpp_smart.ko`. It
   keeps `librockchip_mpp.so` and `kmpp.ko`.
3. A release of the image comes with its source: a file with the output of `make legal-info` of
   Buildroot, and the source of the kernel, U-Boot and `kmpp.ko` with the changes of this repository.
4. The first release has no Wi-Fi and no Bluetooth, unless SeekWave gives a licence for the firmware.

## Reason

- The GPL asks for the source of each GPL program in the image. The release must give it, or a
  written offer for it.
- Some parts have no licence text that permits a copy. A public release is a copy.
- The bridge loads one Rockchip library only. A smaller image has fewer licences to obey.
- This is a reading of the licence files by an agent. It is not legal advice.

## Evidence

The files of the SDK `Luckfox_Aura_SDK_202611` and of the image on one Aura, read on 2026-12-27.

| Part of the image | Licence in the SDK | Asks for | Used by the bridge |
|---|---|---|---|
| Kernel 6.1, U-Boot | GPL-2.0 | the source with the changes | yes |
| Buildroot packages, approximately 100 | GPL-2.0, GPL-3.0 (`bash`, `gzip`, `nano`, `readline`, `rsync`, `wget`), LGPL, MIT, BSD, Apache-2.0 and others | the source of the GPL and LGPL ones, and the texts | some |
| `ffmpeg` 6.1.3, built with `BR2_PACKAGE_FFMPEG_GPL` | GPL-2.0-or-later | the source | no |
| Loader files of `rkbin` | Rockchip, permits use and copies | keep the notice; no reverse engineering | yes, at start-up |
| `librockchip_mpp.so` | Apache-2.0 and MIT | the texts | yes |
| `kmpp.ko` | MIT or GPL, 179 C files in the SDK | the text | yes: it makes `/dev/mpp_service` |
| `kmpp_smart.ko` | the module says `proprietary`; the SDK has only assembly that a compiler wrote | no permission found | no |
| `rockit.ko`, `rockit_base.ko`, `rockit_osal.ko` | the modules say GPL or MIT/GPL; the SDK has only assembly that a compiler wrote | source in the form for changes, which the SDK does not have | no |
| `librockit.so`, `librknnrt.so`, the `iva`, `avs` and `prerecord` libraries | no licence file found | no permission found | no |
| `rkai` | Rockchip, "as is", with no permission to copy | no permission found | no |
| `librkaiq.so`, `librga.so`, `librkllmrt.so`, `rkipc` | Apache-2.0 or BSD-3-Clause | the texts | no |
| Source Han Sans fonts | no licence file in the SDK | the text of the font licence | no |
| Wi-Fi and Bluetooth firmware of SeekWave (`SWT6621S_*.bin`) | no licence file found; the drivers are GPL-2.0 | no permission found | no |

- The bridge process on the Aura has one Rockchip library open, `librockchip_mpp.so.0`. The other
  libraries are of glibc and GCC.
- `/oem/usr` has 104 MB of libraries, 24 MB of shared files and 18 MB of modules.
- `tools/crate_licences.py` finds 57 crates in the Aura program and 71 in the Windows program. Each has
  a permissive licence. One, `v4l2-sys-mit`, has no licence file. The list gives its licence, MIT.

- The board, one run: with the modules `rockit`, `rockit_base`, `rockit_osal` and `kmpp_smart` unloaded,
  the encoder test of [ADR-VYB4](VYB4-the-encoder-budget-of-the-aura.md) gave the same rates for one
  stream of 1280x720: 101 and 53 Mpx/s, against 100 and 53 Mpx/s with them.
- An image without these parts was not built.

## Consequences

- With no GPL-3.0 programs, no rule about the installation of a changed version applies. A user can
  also write their own image over USB, because the loader does not check a signature.
- A change of the image needs a new test on the board: the start, both cameras, and an update.

## Open work

See [open-work.md](../open-work.md).
