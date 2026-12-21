# 2P2H — Warnings for a USB 3 camera on a slow link and for skipped frames

**Status:** accepted, 2026-12-21 (the user approved the two warnings; an agent selected the details). Absorbed into [`specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug`](../../specs/phase1-bridge.md#9-frame-handling-config-and-hot-plug), 2026-12-21 (at landing, before the first push; no PR yet).

## Decision

1. The bridge counts the frames that are missing in the capture sequence. One count, `frames_skipped`,
   holds the frames that the driver discarded and the frames that the bridge discarded because the
   driver marked them as damaged.
2. The count starts again with each stream. The frames at the start of a stream and between two
   streams are not in it. A step back of the sequence number is a restart, not a gap.
3. The first skipped frame gives a warning at once. Then there is at most one warning in 10 s for each
   camera. It gives the number of skipped frames and of all frames since the last warning.
4. The count is in the statistics log. It is not in the register map or in the GenICam XML.
5. On Linux, the bridge gives a warning when it opens a USB 3 camera on a link of 480 Mbit/s or less.
   A SuperSpeed capability in the sysfs file `bos_descriptors`, or a bcdUSB of 3.00 or more, shows a
   USB 3 camera. When that file is missing, a bcdUSB of 2.10 or more only shows a possible USB 3
   camera, and the warning says so.

## Reason

On a LuckFox Aura, a bad cable had a link of 5000 Mbit/s and lost approximately 1 frame in 100. The
kernel discarded the damaged frames, and the bridge logged nothing. The numbers of that test are not
in this log.

## Consequences

- When the camera is in a start loop, the warning for a slow link comes again at each open.
- When each frame of a stream is damaged, there is no good frame after a gap, so there is no count.
  The bridge then opens the camera again after its stall limit.

## Evidence

Code of Linux:

- The UVC driver increases the sequence number for each frame of the camera, also when it has no
  buffer: [`uvc_video.c`, version 6.1](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/media/usb/uvc/uvc_video.c#L1067-L1075).
- In version 6.1, the driver never sets the error flag on a damaged frame. `nodrop=1` then gives the
  damaged frame with no flag:
  [`uvc_queue.c`, version 6.1](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/media/usb/uvc/uvc_queue.c#L473-L487).
- From version 6.14, the driver sets the flag, and `nodrop=1` is the default:
  [`uvc_queue.c`](https://github.com/torvalds/linux/blob/38fec10eb60d687e30c8c6b5420d86e8149f7557/drivers/media/usb/uvc/uvc_queue.c#L480-L481) and
  [`uvc_driver.c`](https://github.com/torvalds/linux/blob/38fec10eb60d687e30c8c6b5420d86e8149f7557/drivers/media/usb/uvc/uvc_driver.c#L35).
- `bos_descriptors` is in sysfs from version 6.9. A read of it copies the data that the kernel already
  has: [`sysfs.c`, version 6.9](https://github.com/torvalds/linux/blob/a38297e3fb012ddfa7ce0321a7e5a8daeb1872b6/drivers/usb/core/sysfs.c#L894-L914).

A USB 2.0 laptop webcam reports bcdUSB 2.01 and a BOS descriptor with no SuperSpeed capability. A
unit test uses a copy of that descriptor. Unit tests cover rules 1, 2, 3 and 5.

## Alternatives rejected

- **A BOS request to the camera on an old kernel.** It is a control transfer, and it needs write
  access to the USB device node.
- **bcdUSB alone.** A USB 2.0 device can also report 2.10.

## Not repeated

- Do not set `nodrop=1` on a kernel before version 6.14. The bridge then sends damaged frames.
