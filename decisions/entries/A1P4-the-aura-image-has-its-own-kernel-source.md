# A1P4 — The Aura image takes its kernel from Rockchip and kernel.org, not from the SDK

**Status:** accepted, 2026-12-30 (user: kernel 6.1.197 and the extra protections. The details are of the
implementation).

## Decision

1. `tools/aura_kernel.py` makes the kernel source of the image: the Rockchip kernel (`develop-6.1`, version 6.1.172)
   with the changes of kernel.org from 6.1.172 to 6.1.197. Commit IDs give each source, and the tool stops when the
   result is not the tested tree.
2. From the kernel of the SDK it takes only the board files of LuckFox: the device tree and the config.
3. Where the two sources clash, a file that the Aura does not use stays as Rockchip has it.
   `kernel/update/clashes.patch` holds the other files.
4. The kernel has `STACKPROTECTOR_STRONG`, `RANDOMIZE_BASE`, `HARDENED_USERCOPY` and `FORTIFY_SOURCE`.
5. A change of the kernel builds the drivers of the SDK again. The build stops when a driver of the image is for a
   different kernel.
6. The series 6.1 gets fixes until December 2027. Before that date, the image must move to a later series.

## Reason

- The newest SDK of LuckFox has the kernel 6.1.141. Approximately 18 000 changes came after it. Some of them correct
  memory faults in the code that receives network packets.
- The Rockchip kernel has newer drivers for the camera ports, the encoder and the Ethernet port of this chip.
- The Rockchip kernel gives 41 clashes with the fixes of kernel.org. The kernel of the SDK gives 49, from 6.1.141.
- The changes of LuckFox in the kernel are small: the board files, a display and a touch panel.

## Evidence

Measured on 2026-12-30 on a LuckFox Aura with the image `0.1.0+g1c0575f` (kernel 6.1.197, MPP 1.1.0). The cameras were an
OV9281 (120 fps) and an IMX219 (30 fps) over CSI and a USB camera (120 fps), at the same time. The receiver was
`4NGP-stream-receive.py` on a Windows computer with a direct cable. "Lost by the receiver" is a frame that the Aura
sent. Each row is one run of 1 hour.

| Load of the computer | Frames received | Dropped by the Aura | Lost by the receiver | Ethernet pause frames |
|---|---|---|---|---|
| 77 % to 98 % for much of the hour | 875 107 | 12, all of the USB camera | approximately 97 000 | not measured in the run |
| mean 35 %, highest sample 90 % | 970 734 | 0 | 1472 | 8 |

- The counter of pause frames was 4760 after the first run, for all the time since the start of the board.
- A possible cause of the 12 drops: the busy computer sends pause frames, and the queue of the bridge holds 2 frames.
  This is not proven, and the runs do not exclude the new kernel.
- The chip had 59 °C to 60 °C at the end of each run. The kernel log had no fault.
- The Ethernet port still does not work after software sets it down and up. Only a restart corrects it.

## Consequences

- The image has no driver for the displays and the MIA1321 sensor that LuckFox added. The bridge does not use them.
- In the drivers for SPI, audio and the one-time memory, and in the GPIO driver, the fixes of kernel.org after 6.1.172
  that clash are not there. The files stay as Rockchip has them. The Aura does not have the hardware of the ITS
  interrupt driver.
- The first build with a new kernel fetches approximately 700 MB more.

## Alternatives rejected

- The kernel of the SDK with the fixes of kernel.org. It has more clashes, and it does not get the driver fixes of
  Rockchip.
- The Rockchip kernel 6.12. The drivers for the camera, the encoder and Wi-Fi need more work, and the bridge has no
  need for it now.
- The whole difference as a patch in this repository. It has more than 300 000 lines, and nobody can review it.
