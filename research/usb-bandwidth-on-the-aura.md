# More USB cameras on one LuckFox Aura

**Status:** open, 2026-12-23. Nothing here is built or tested on an Aura.

## Subject and questions

A USB camera reserves a fixed part of the bus before it streams. The MJPEG cameras of the project reserve
more than they send. Thus the bus can refuse a camera although its data would fit.

- Can a change to the Linux camera driver `uvcvideo` give each camera a smaller reservation (a "cap")?
- How many more cameras would one Aura then take?
- Can a setting do the same with no change to the driver?

The answers help the Rust bridge and also another capture program on the same board, because the limit is in
the kernel. CSI cameras do not use USB.

## Result

- **Do not build the cap now. Test one existing kernel setting first.**
- The four USB-A ports share one USB 2.0 controller. Its limit is a number in the Linux driver, not in the
  hardware. The setting `uframe_periodic_max` can increase it from 100 µs to 124 µs of each 125 µs.
- By calculation, the USB-A ports then take two USB 2.0 cameras in any mode, not one. No camera reserves less,
  so no frame can be too large for its reservation.
- A cap gives an OV9281 almost nothing at 120 fps. Together with the setting, or with a powered hub, it can
  give one more OV9281 at 60 fps.

## Facts

"Measured" is a measurement of this project or of SkellyCam. "Source" is a fact from code or from a document.
"Calculated" and "guess" are not tested.

### The Aura

- Source: the image has kernel 6.1.141 from the LuckFox SDK. `uvcvideo` is built into the kernel and is not a
  module (`CONFIG_USB_VIDEO_CLASS=y`). A patch thus needs a new image, but no DKMS and no Secure Boot key.
- Source: `ehci-sched.c` and `ehci-sysfs.c` of the SDK are the same as in Linux 6.1. `uvc_video.c` has small
  differences, and none is in the code that this note uses.
- The board has two USB controllers for cameras:

| Ports | Controller | Who decides if a camera fits |
|---|---|---|
| Four USB-A ports behind one hub ([Phase 1 spec, section 2](../specs/phase1-bridge.md#2-cameras-and-hardware-targets)) | EHCI, USB 2.0 only (`usb@21480000` in `rv1126b.dtsi`; measured as `ehci-platform` in [ADR-2TAE](../decisions/entries/2TAE-ehci-host-frame-number-wraps-at-512.md)) | The Linux driver, with a software table |
| One USB-C port | DWC3 with xHCI, 5 Gbit/s and USB 2.0 (`usb@21500000`) | The controller (verify) |

- A USB 3.0 hub on the USB-C port has two separate budgets: one for USB 3.0 cameras and one for USB 2.0
  cameras. The cameras need a powered hub.
- The USB-C port also has the debug connection of the board
  ([ADR-NT0Q](../decisions/entries/NT0Q-usb-3-0-and-two-csi-cameras-at-once.md)).

### The limit of the USB-A ports

- Source: the driver permits 100 µs of reserved transfers in each microframe of 125 µs
  ([`ehci-hcd.c`](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/usb/host/ehci-hcd.c#L479)).
  It refuses a camera that does not fit
  ([`ehci-sched.c`](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/usb/host/ehci-sched.c#L1363)).
- Source: root can write a value from 100 to 124 to `uframe_periodic_max` in sysfs, while the system runs
  ([`ehci-sysfs.c`](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/usb/host/ehci-sysfs.c#L81-L97)).
  The value goes back to 100 at a restart.
- Source: the author of this setting made it for two USB 2.0 video devices that needed 110 µs together. The two
  devices worked together on one Intel controller at that value. The patch warns that hardware is usually not
  tested above the standard limit, and that little time stays for other traffic [@smelkov-ehci-limit].

Calculated with the macro `HS_USECS_ISO`
([`hcd.h`](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/include/linux/usb/hcd.h#L644-L648)):

| Reservation | Bytes for each microframe | Time | Cameras at 100 µs | Cameras at 124 µs |
|---|---|---|---|---|
| 24.6 MB/s, the largest at USB 2.0 | 3072 | 61 µs | 1 | 2 |
| 24.5 MB/s, OV9281 at 60 and 120 fps | 3060 | 61 µs | 1 | 2 |
| 23.0 MB/s, OV9281 at 1280x720 and 30 fps | 2880 | 57 µs | 1 | 2 |
| 15.9 MB/s, the next smaller known setting of the OV9281 | 1984 | 40 µs | 2 | 3 |

- The time includes the worst case of bit stuffing. Two full reservations need 122 µs with it.
- Another device on these ports also uses reserved time, for example the hub itself. Only 2 µs stay with two
  cameras. Thus the second camera can still be refused (verify).

### What the cameras reserve and send

Measured by SkellyCam on one laptop with an Intel xHCI controller, one run
([bandwidth note](https://github.com/domisjustanumber/skellycam/blob/2acad5b1d48ff478d3064a575620a9477dab25ac/research/usb_cameras/bandwidth/linux/MJPEG_BANDWIDTH_NOTE.md)).
"Sends" is the largest frame of a 3 s check times the frame rate. It depends on the scene, and it is not the
worst case.

| Camera | Mode | Reserves, MB/s | Sends, MB/s |
|---|---|---|---|
| DECXIN OV9281, USB 2.0 | 60 and 120 fps, all sizes | 24.5 | 3.2 to 15.4 |
| ELP AR0234, USB 3.0 | 60 fps, all sizes | 131.1 | 2.5 to 5.7 |
| ELP AR0234, USB 3.0 | 80 to 150 fps | 196.6 | 3.3 to 11.2 |

- The note does not give the OV9281 at 60 fps alone. Half of 15.4 is 7.7 MB/s (guess: the same frame size at
  the two rates).
- The ELP AR0234 also streams 1920x1080 at 120 fps on a USB 2.0 link, with frames of 61 kB or less
  ([ADR-R2Y4](../decisions/entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md)). Its reservation there is
  not measured. It cannot be more than 24.6 MB/s.
- Not measured: the two DECXIN AR0234 cameras, and the worst-case frame of each camera.
- Measured by SkellyCam: while one USB 3.0 camera held the largest reservation, the Intel controller also
  refused changes of USB 2.0 cameras on other ports
  ([findings, section 5](https://github.com/domisjustanumber/skellycam/blob/2acad5b1d48ff478d3064a575620a9477dab25ac/research/usb_cameras/results/linux/laptop/FINDINGS.md)).
  The USB-C controller of the Aura can have such a limit (verify).

### What fits on one Aura

Calculated. The limit of the USB-C port is 48 MB/s for USB 2.0 and 450 MB/s for USB 3.0 (from the bandwidth
note, verify on the Aura). The bridge takes at most 4 cameras, so no number is above 4. "Setting" is
`uframe_periodic_max` 124. "Cap" is 15.9 MB/s for the OV9281 at 60 fps, and approximately 20 MB/s or more for
the AR0234 on USB 3.0 (verify that it has such an alternate setting).

| Cameras | Now | Setting | Cap | Setting and cap |
|---|---|---|---|---|
| **No hub: USB-A ports and one camera on USB-C** | | | | |
| 120 fps, OV9281 on USB-A, any camera on USB-C | 2 | 3 | 2 | 3 |
| 60 fps, the same | 2 | 3 | 3 | 4 |
| **With a powered USB 3.0 hub on USB-C** | | | | |
| OV9281 only, 120 fps | 2 | 3 | 2 | 3 |
| OV9281 only, 60 fps | 2 | 3 | 4 | 4 |
| AR0234 only, 120 fps, with those on USB-A at USB 2.0 speed | 3 | 4 | 4 | 4 |
| AR0234 only, 60 fps, the same | 4 | 4 | 4 | 4 |
| Two OV9281 and two AR0234, 120 fps | 4 | 4 | 4 | 4 |

- **The gain is small at 120 fps for the OV9281.** It sends up to 15.4 MB/s, and the next smaller setting is
  15.9 MB/s. A margin of 3 % is not safe, so the table counts no gain from the cap.
- With a hub and a mix of the two models, 4 cameras fit now, with no change.
- The network is not the limit: four cameras at 16.2 MB/s are 518 Mbit/s.

### Other ways

- Source: the quirk `UVC_QUIRK_FIX_BANDWIDTH` of `uvcvideo` does not help. The driver uses it only for
  uncompressed video
  ([`uvc_video.c`](https://github.com/torvalds/linux/blob/830b3c68c1fb1e9176028d02ef86f3cf76aa2476/drivers/media/usb/uvc/uvc_video.c#L201-L203)).
- Source: a patch that extends this quirk to MJPEG was sent to the Linux developers in 2017
  [@rojtberg-mjpeg-quirk]. The driver of the image does not have it.
- A cap in `uvcvideo` is small: replace `dwMaxPayloadTransferSize` at the end of `uvc_fixup_video_ctrl` for a
  listed USB ID and mode. The driver then selects a smaller alternate setting. The cost is not the code. It is
  the measurement of each camera model, firmware and mode, and a kernel patch to keep.

## Risks

For the setting:

- Hardware that is not tested above 100 µs can lose packets. The RV1126B has not been tested.
- Other traffic on the USB-A ports gets little time when the two cameras fill their packets. The controls of the
  cameras use this time.

For the cap, a test is necessary for each camera model and firmware:

- A frame that does not fit can be cut, dropped, or stop the camera.
- The cap must cover the highest rate in a frame, not only the mean rate. A camera can send the data of a
  frame in a part of the frame time, also at 60 fps (guess).
- The worst-case frame is not known. A bright scene with much detail or a high gain gives larger frames.
- A camera can have no fit between the listed alternate settings. The full list of each model is not recorded.

## Next step

### Test 1: the setting (one person, approximately 45 minutes)

Use an Aura with the present image, two OV9281 cameras on USB-A ports, and a bright scene with much detail. No
new image is necessary. Stop the bridge first.

1. Keep the file `descriptors` of each camera from `/sys/bus/usb/devices/<port>/`. It has all the alternate
   settings. If an AR0234 is there, connect it to a USB-A port and to the USB-C port, and keep the two files.
2. Record one camera alone for 60 s at 1280x800 and 120 fps with
   `gige-bridge record --usb-port <port> --width 1280 --height 800 --fps 120 --exposure-us 4000 --frames 7200`.
   Do the same with the other camera. `sequence_gaps` must be 0.
3. Start the two recordings at the same time. The kernel must refuse the second camera with ENOSPC ("No space
   left on device"). If the two cameras stream, the calculation in this note is wrong. Then stop and correct
   the note.
4. Set the limit:
   `for f in /sys/bus/platform/drivers/ehci-platform/*/uframe_periodic_max; do echo 124 > "$f"; done`.
5. Start the two recordings again for 60 s, then for 10 minutes (`--frames 72000`). When CSI cameras are
   connected, stream them in the long run too.
6. Change the exposure of one camera while the two cameras stream. This checks that a control still gets through.
7. Restart the board. This puts the limit back.

**Good result:** the two cameras stream at 120 fps for 10 minutes with 0 sequence gaps, no damaged frame and no
USB error in the kernel log. Then add one line to a start-up script of the image, with a decision entry.

**Do not build the setting** when the second camera is still refused, or when the long run has gaps that the
runs with one camera do not have.

### Test 2: the cap (only when a cap is still necessary)

Do this test only when a setup needs four OV9281 cameras at 60 fps. It needs a test image with a patched kernel.
A full build takes approximately 53 minutes
([ADR-78A4](../decisions/entries/78A4-the-aura-image-builds-on-windows.md)). The test takes approximately 1 hour
for each camera model (guess).

1. Get the worst-case frame of the model in each mode first, with a noise pattern on a screen.
2. Stream the noise pattern with no cap, then with each smaller alternate setting, for 60 s each.
3. Compare the frame sizes, the sequence gaps and the end marker of each JPEG with the run that has no cap.

**Do not build the cap** for a mode when a setting with a margin of 25 % above the worst case (guess) loses,
cuts or shrinks one frame.
