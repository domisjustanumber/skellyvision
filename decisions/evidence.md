# Decision log: evidence entries

<!-- kit:evidence-intro -->
These entries are `evidence`: measurements. They are not in the read path. Scan these rows before
you make a measurement, and read the entries that apply ([Rules](README.md#rules)). An entry that an
accepted entry uses, or that a later measurement replaces, is in [historical.md](historical.md).
<!-- /kit -->

### Evidence

| # | Decision | Status |
|---|----------|--------|
| [2TAE](entries/2TAE-ehci-host-frame-number-wraps-at-512.md) | The host USB frame number wraps at 512 on the LuckFox Aura; the clock recovery compares only the low 8 bits | evidence |
| [R2Y4](entries/R2Y4-first-10-minute-runs-on-the-luckfox-aura.md) | On the LuckFox Aura, 2x 720p120 and 1x 1080p120 ran for 10 minutes with no lost frame, and a camera came back after each of 3 unplugs; the frames were small | evidence |
| [41QJ](entries/41QJ-usb-3-0-cables-that-lose-frames.md) | A USB 3.0 cable can link at 5000 Mbit/s and still lose frames; only the sequence gaps and the `uvcvideo` trace show it | evidence |
| [BDC0](entries/BDC0-ov9281-over-csi-on-the-luckfox-aura.md) | An OV9281 on `CSI0` of the LuckFox Aura streams 8-bit H.264 at 1280x800 and 120 fps with no loss; the changes that the driver needs | evidence |
| [B3K8](entries/B3K8-two-ov9281-over-csi-at-once.md) | Two OV9281 cameras on `CSI0` and `CSI1` stream together at 1280x800 and 120 fps with no loss; the driver of this repository runs | evidence |
| [C10Z](entries/C10Z-one-hour-of-two-csi-cameras-on-the-aura.md) | Two OV9281 cameras over CSI stream at 1280x800 and 120 fps for one hour with no lost frame; the bridge uses 54 % of one core and the SoC stays below 53 °C | evidence |
| [VB8K](entries/VB8K-one-hour-of-the-aura-image-with-send-times.md) | The Aura image streams two OV9281 cameras for one hour with fq send times and no lost frame; the bridge uses 85 % of one core at 194 Mbit/s | evidence |
| [NT0Q](entries/NT0Q-usb-3-0-and-two-csi-cameras-at-once.md) | A USB 3.0 AR0234 at 1080p120 and two CSI OV9281 cameras stream at once for 60 s with no lost frame | evidence |
| [QN83](entries/QN83-how-steady-the-timestamp-latch-is.md) | The latch maps the clock with steps of 2 µs rms with two streams; its constant error is not known, at most 140 µs | evidence |
| [Z3TW](entries/Z3TW-the-timestamp-latch-on-windows.md) | On Windows the timestamp latch has steps of 1 to 6 µs rms and a lowest round trip of 94 to 104 µs; its constant error is not known, at most approximately 50 µs | evidence |
| [78A4](entries/78A4-the-aura-image-builds-on-windows.md) | `tools\build-aura-image.cmd` makes the signed Aura image from nothing on Windows 11 with Docker Desktop in 53 minutes; no board started it yet | evidence |
| [14F0](entries/14F0-an-aura-stream-names-its-range-and-matrix.md) | An H.264 stream of the LuckFox Aura names full range and the BT.601 matrix, and no primaries and no transfer; its MPP library accepts the two keys | evidence |
| [6NYT](entries/6NYT-the-ci-job-makes-the-aura-image-with-the-local-tool.md) | The CI job makes the signed Aura image with `tools/build_aura_image.py` in 49 minutes, and each check of the tool passes; no board started that image | evidence |
| [VDC0](entries/VDC0-frames-of-more-than-100-packets-need-a-flow-limit.md) | With `flow_limit 100` of fq, each JPEG frame of 388 packets loses packets and the bridge gets no error; with 10000 none does | evidence |
| [T4K2](entries/T4K2-the-aura-starts-again-after-poweroff.md) | The power chip of the Aura switches off at `poweroff` and starts again immediately while the supply is connected; `halt` keeps the board stopped | evidence |
| [3K2Z](entries/3K2Z-first-start-of-an-aura-with-the-default-config.md) | An Aura image with the default config and no config file of the user starts and streams two CSI cameras and a USB camera at once for 30 s with no lost frame | evidence |
| [27SF](entries/27SF-the-aura-image-without-the-parts-with-no-licence.md) | The Aura image without the unlicensed parts streams three cameras; Wi-Fi works with added firmware, and the board recovers from a bad file | evidence |
| [4NGP](entries/4NGP-no-camera-of-the-aura-loses-an-image-in-16-hours.md) | A USB camera and two CSI cameras of an Aura give each image for 16 hours on the board, and for one hour over the network, with none lost or damaged | evidence |
| [HCZ9](entries/HCZ9-the-aura-spreads-its-packets-at-normal-rates.md) | The packets of three streams leave an Aura with no burst at 180 Mbit/s; at 505 Mbit/s the board stalls for 0.9 to 2.2 ms some times | evidence |
| [T0YK](entries/T0YK-the-highest-data-rate-of-the-aura.md) | The Aura streams three cameras at up to 492 Mbit/s with no loss; from 539 Mbit/s one sender thread, with one system call for each packet, is too slow | evidence |
| [A2N9](entries/A2N9-the-aura-streams-three-cameras-for-eight-hours-with-no-loss.md) | An Aura streams two CSI cameras and a USB camera for eight hours at 278 Mbit/s; all 7,777,264 images arrive, and the bridge uses 32 MB at the end | evidence |
| [6CQC](entries/6CQC-windows-maintenance-stops-a-receiver-for-a-moment.md) | The start of Windows maintenance makes a receiver lose 9 images: the program stands still, and the queue of viva-genicam holds only 16 images (0.13 s) | evidence |
| [7Z4R](entries/7Z4R-a-longer-queue-keeps-the-images-of-a-receiver-that-stops.md) | A queue of 512 images or 64 MiB in viva-genicam loses no image while a receiver stops for 3 s; the queue of 16 images loses 758 to 760 of three cameras | evidence |
| [5NND](entries/5NND-three-cameras-with-a-shared-throughput-limit.md) | Three cameras of an Aura lose no image with a shared limit of 250 Mbit/s or more, and the rate stays under the limit; with 200 Mbit/s the images do not fit | evidence |
| [6KVM](entries/6KVM-ten-minutes-at-910-mbits.md) | An Aura sends four made-up streams at 910 Mbit/s for 10 minutes, with a limit of 950; it drops 7 of 288,270 images and the network loses none | evidence |
| [WBF9](entries/WBF9-four-streams-with-large-images-for-10-minutes.md) | An Aura sends two CSI cameras and two replays of 150 kB JPEG images at 443 Mbit/s for 10 minutes; all 234,061 images arrive; no USB camera gave the large images | evidence |
