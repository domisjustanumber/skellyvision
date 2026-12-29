# 1KXF — The bridge streams the IMX219 in colour with the frame-start time of the CSI-2 receiver

**Status:** evidence; used by [8WXC](8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md) (2026-12-29, no PR yet), 2026-12-29 (colour camera task).

## Measurement

The bridge streams an IMX219 through the ISP as H.264 in colour, together with an OV9281 and a USB camera, with no lost
frame. The time of a picture of the ISP is the frame-start interrupt of the CSI-2 receiver. Thus it has the same
meaning as the time of a mono camera, and the timestamp code needs no second path. It serves
[ADR-8WXC](8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md).

One LuckFox Aura, image `0.1.0+gcbb361d` with the bridge of the commit before this entry, kernel 6.1.141,
2026-12-29. An IMX219 was on `CSI1`, an OV9281 on `CSI0`, and one USB camera on the hub.

`gige-bridge rx --seconds 60` on a Windows computer with a direct 1 Gbit/s cable, packets of 1500 bytes, one run:

| Camera | Frames | Incomplete | Rate | Bitrate | Interval jitter |
|---|---|---|---|---|---|
| IMX219, 1920x1080, H.264 colour | 1797 | 0 | 30.0 fps | 146 Mbit/s | 26 µs |
| OV9281, 1280x800, H.264 mono | 7187 | 0 | 119.9 fps | 53 Mbit/s | 24 µs |
| USB, 1280x800, MJPEG | 7173 | 0 | 120.1 fps | 22 Mbit/s | 46 µs |

The rates come from the mean interval. 8 frames of the IMX219 needed a packet resend.
Three more runs of 4 s, each with a new start of the streams, also had no incomplete frame.

The script `scripts/1KXF-isp-frame-start.py` ran one time with 600 pictures. It compares the time of each picture with
the event that the receiver sends at its frame-start interrupt:

| Picture time minus event time | Value |
|---|---|
| Median | -2.8 µs |
| Range | -7.5 µs to -1.8 µs |
| Standard deviation | 0.6 µs |

Facts for the code:

- The ISP driver refuses a DMA buffer that has no room for a multiple of 16 rows. For 1080 rows, the buffer needs the
  size for 1088 rows. The chroma still starts after row 1080.
- MPP takes this layout with `prep:ver_stride` at 1080.

This entry corrects two texts of [ADR-1JD7](1JD7-the-isp-applies-fixed-parameters-as-calculated.md): the time of a
picture is not from the ISP, and the difference between the two frame starts is now measured.

## Limits

- The offset from the start of exposure to the frame start is not measured. It needs the timing rig.
- No run was longer than 60 s.
