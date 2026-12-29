# CSI cameras and hardware H.264: Phase 2 spec

2026-12-21, Dom Scott

This spec is a normative document of this repository ([`AGENTS.md`](../AGENTS.md#4-project-rules)). A
change to it needs a decision entry. The entries that record the Phase 2 decisions are in the
[decision log](../decisions/README.md): [ADR-6C6V](../decisions/entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md),
[ADR-7CBK](../decisions/entries/7CBK-flat-chroma-all-intra-h264-for-csi.md),
[ADR-4CFV](../decisions/entries/4CFV-csi-timestamps-from-frame-start.md),
[ADR-X947](../decisions/entries/X947-encoder-budget-and-csi-modes.md),
[ADR-K1FC](../decisions/entries/K1FC-csi-sensor-detection-at-boot.md),
[ADR-27A5](../decisions/entries/27A5-one-led-timing-rig.md) and
[ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md).

Status: agreed with Dom over three rounds of questions on 2026-12-15 and 2026-12-16. Items
marked "verify" come from public sources and must be checked on the Aura.

## 1. Goal and scope

The bridge also takes MIPI CSI cameras on a Rockchip SoC. It encodes the frames of each CSI
camera to H.264 on the hardware encoder of the SoC, and sends them on one stream channel for each
camera, beside USB cameras.

- The lowest mode is 1280x720 at 30 fps. Above that, the aim is the highest resolution and frame
  rate that the CSI lanes and the encoder allow.
- CSI capture runs only on Rockchip Linux: the LuckFox Aura (RV1126B) first, then the RK3668-class
  board. Windows and the laptop stay USB only, because they have no CSI input.
- The Rockchip code is behind the cargo feature `rockchip`. A build without it runs on any
  system, as in Phase 1.
- USB cameras stay MJPEG with no decode (Phase 1). The bridge encodes only raw frames.
- Phase 3 adds GPIO triggers from the Aura to the camera modules, strobe and action commands. Phase 2
  keeps the hooks for it (section 5 and section 9).

Out of scope for Phase 2:

- `rkaiq`, the image processing library of Rockchip, and its tuning files. Exposure, gain and white balance
  are manual. Only a colour CSI camera uses the ISP, with fixed parameters
  ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- JPEG encoding of CSI frames. The JPEG encoder of the SoC is a later fallback.
- H.264 decode in SkellyCam. That is a separate task. Section 10 gives its requirements.

## 2. Cameras and hardware

| Sensor | Full size | Lanes | Connector on the Aura | Driver |
|---|---|---|---|---|
| OV9281 | 1280x800 | 2 | 15-pin module, 15-to-22-pin cable | `ov9282` of Linux v6.6 ([`kernel/`](../kernel/README.md)) |
| IMX219 (Raspberry Pi Camera Module 2) | 3280x2464, used at 1920x1080 | 2 | 15-pin module, 15-to-22-pin cable | `imx219` of the SDK kernel, with three additions (step 6) |
| VEYE RAW-MIPI-AR0234M | 1920x1200 | 2 or 4 | J9 (22-pin), no adapter | VEYE `mvcam`, ported (step 3) |
| VEYE MV-MIPI-GMAX4002M | 2048x1200 | 2 or 4 | 30-pin, through the ADP-MV1-V2 adapter | VEYE `mvcam`, ported (step 4) |

The OV9281, the AR0234M and the GMAX4002M are global shutter and mono. The order of the work is OV9281,
AR0234M, GMAX4002M.

The IMX219 is colour, with a rolling shutter. It is for tests of colour H.264
([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)). Do not use
it for motion capture or calibration.

The Aura has two 4-lane CSI ports with the 22-pin pinout of the Raspberry Pi 5. Each port can
split into 2+2 lanes (verify). The bridge uses the 4-lane ports first, for 2 CSI cameras. The 2+2
split comes later. The bridge has at most 4 stream channels in total, USB and CSI together.

The drivers ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)):

- The kernel parts (driver copies and ports, device tree and config fragments) are in
  [`kernel/`](../kernel/README.md). Each file there is GPL-2.0-only, with an SPDX tag. The bridge
  program stays MIT.
- The port of `mvcam` keeps the trigger mode and trigger source controls working, for Phase 3. Phase 3
  also documents the FSIN wiring of the OV9281.
- Offer the port to VEYE only on the word of the user.

## 3. Capture path

1. The sensor sends 8-bit mono over MIPI CSI-2.
2. VICAP (the `rkcif` driver) writes each frame to memory with no ISP, in the format `GREY`.
3. The bridge gives VICAP its own DMA buffers (`V4L2_MEMORY_DMABUF`). Each buffer has NV12 size:
   a luma plane of stride x aligned height, then a chroma plane of half that. The bridge fills
   the chroma plane with 128 once, when it allocates the buffer.
4. VICAP writes only the luma plane, so each filled buffer is an NV12 picture with flat chroma.
5. The encoder reads the same buffer as NV12, with no copy.

Rules:

- The luma stride of VICAP must be a multiple of 16, because the encoder needs it. The bridge
  refuses a mode with another stride.
- The buffers come from a DMA heap. The config key `dma_heap` names the heap. The default tries
  `system-dma32`, then `system`, then `cma` (verify on the Aura).
- If VICAP refuses a buffer that is larger than its `GREY` image, the fallback is one copy per
  frame into an NV12 buffer with flat chroma (not built yet).
- The sensor controls are on the sensor subdevice: exposure (`V4L2_CID_EXPOSURE`, in lines),
  analogue gain, and the frame rate through vertical blanking, or through the frame interval of
  the subdevice when the driver has no blanking controls.

The Y8 replay source (section 9) gives the same NV12 pictures from PGM files on any system.

### Colour cameras

These rules apply to a colour CSI camera
([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)). The path of a mono camera does not change.

1. The sensor sends 8-bit Bayer data. VICAP gives it to the ISP.
2. The main path of the ISP writes NV12 pictures into the DMA buffers of the bridge. The stride is a multiple of 16.
3. The encoder reads the same buffer, with no copy.

The bridge sends one fixed set of parameters to the ISP before the stream starts:

- black level;
- white-balance gains for red and blue, from the config;
- debayer;
- colour matrix;
- gamma;
- RGB to Y'CbCr, BT.601 in full range, as the SPS names them (section 4).

The values other than the gains are constants for each sensor. Do not take a value from a tuning file of
Rockchip. The bridge does not convert a raw picture on the CPU.

## 4. Encoding

- Codec: H.264 High profile, 4:2:0. The chroma planes of a `Mono8` source are flat (U = 128, V = 128). Its picture is
  mono, and the stream is a standard 4:2:0 stream, so each decoder, hardware decoders too, takes
  it. The bridge does not use 4:0:0.
- The chroma of a colour source is real
  ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- Each access unit is SPS, PPS and one IDR picture, so each frame decodes alone. There is no SEI
  and no AUD.
- The SPS names full range (`video_full_range_flag` 1) and the BT.601 matrix (`matrix_coefficients` 5). It
  names no primaries and no transfer ([ADR-TT2S](../decisions/entries/TT2S-the-h264-stream-names-its-range-and-matrix.md)).
- The bridge reads only the start of an access unit, up to its first slice, to check its form and to get
  the fields of the GVSP leader ([ADR-VYB4](../decisions/entries/VYB4-the-encoder-budget-of-the-aura.md)).
- GOP length is a GenICam feature, default 1 (all-intra).
- Rate control: a QP range and a highest bitrate. With MPP, the bridge sets the QP of each frame, so
  that the frame stays under its share of the highest bitrate
  ([ADR-5V0M](../decisions/entries/5V0M-the-bridge-sets-the-qp-of-each-frame.md)):
  - The rate control of MPP is off (mode `FIXQP`). The share is the highest bitrate divided by the frame
    rate.
  - When a frame is over its share, the next QP is higher by the steps that the size asks for, with 6 steps
    for a factor of 2. When a frame is more than 3 steps under its share, the QP goes half of the way
    down. Else it stays.
  - The QP stays in the QP range. The first frame gets the middle of the range.
  - MPP returns an empty frame when the frame is larger than its output buffer, which has one byte for each
    pixel. The bridge then drops that frame, sets the QP to the highest value of the range, and goes on
    ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
  - The x264 encoder keeps its own rate control.
- The highest bitrate is the lower of
  200 Mbit/s and an equal part of the throughput limit (900 Mbit/s by default) for each present
  camera. The bridge sets it when the stream starts. It does not use the need of the streams here, because
  the other streams can start later ([ADR-DQG1](../decisions/entries/DQG1-the-streams-share-the-throughput-limit-by-need.md)).
- Encoder back ends behind one interface:
  - MPP, the C library of Rockchip for its video codecs, with feature `rockchip`. The bridge loads
    `librockchip_mpp` at run time, through its own thin bindings. Where MPP has the config keys
    `prep:fix_chroma_*`, the encoder also writes the chroma of a `Mono8` source as 128 itself. There is no GStreamer
    and no rockit.
  - x264 through the `ffmpeg` program, with feature `test-x264`, for tests on any system. It
    matches the MPP settings as closely as x264 can: High profile, 4:2:0 with flat chroma, the
    same GOP, CABAC, the 8x8 transform, no B-frames, the same QP range and bitrate cap. It is
    never in a release build, because x264 is GPL-2.0. The bridge runs `ffmpeg` as a separate
    program and does not link x264.

GVSP:

- Payload type H.264 (`0x0008`), with extended chunks `0x4008` (verify).
- The H.264 leader has the layout of the GVSP dissector of Wireshark: payload data size,
  packetization mode, packet size, `profile_idc`, the constraint flags and `level_idc` of the SPS
  (verify). The packetization mode is 1 (verify).
- The H.264 leader has no timestamp. The receiver takes start of exposure from `ChunkTimestamp`.
- The chunks are the chunks of a JPEG frame. The access unit is the first chunk (id
  `0xB0000007`), in Annex B form, with up to 3 zero bytes of padding.

## 5. Timestamps

- VICAP stamps each buffer at the frame-start interrupt. The clock is CLOCK\_BOOTTIME (verify).
  The config key `csi_clock` can set `monotonic` instead.
- Start of exposure = frame start, converted to CLOCK\_MONOTONIC, minus the exposure, plus the
  per-model offset (`model_offset_ns`) that the timing rig measures (section 9).
- The frames have the new timestamp source 3, "CSI frame start" (`ChunkBridgeTimestampSource`).
- The jitter of the frame-start interrupt limits each frame until Phase 3. Then the bridge stamps
  each frame from the time of its trigger.
- The capture sequence number comes from VICAP, so a frame that VICAP drops shows as a gap.
- The buffer of a colour camera has the time of the same frame-start interrupt
  ([ADR-1KXF](../decisions/entries/1KXF-the-bridge-streams-the-imx219-in-colour.md)). The timing rig measures the
  offset for this path ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- The IMX219 has a rolling shutter. Its start of exposure is the time of the first row. At 1920x1080, the last row
  starts about 20 ms later.

## 6. GenICam features

For a CSI source or a Y8 replay source:

- `PixelFormat` is `Mono8`. For a colour source, it is `YCbCr420_8_YY_CbCr_Semiplanar`, 0x020C0112
  ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- `ImageCompressionMode` is `H264` (value 2). A UVC source stays `JPEG` (value 1).
- The encoder features are in the category `BridgeEncoderControl`, one value for each source:
  `BridgeEncoderGopLength` (default 1), `BridgeEncoderQpMin`, `BridgeEncoderQpMax` and
  `BridgeEncoderMaxBitrate` (bits per second). They can change only while the source does not
  acquire. `BridgeMeasuredBitrate` stays the measured bitrate.
- The default QP range is 10 to 40.
- `OffsetX` and `OffsetY` (step 3) can change only while the source does not acquire.
- No trigger feature shows in GenICam until Phase 3.

## 7. Config

A camera entry takes one of these new source keys:

- `csi_video`: the VICAP video node. `csi_subdev` names the sensor subdevice. Without it, the
  bridge takes the first subdevice whose name holds a known sensor driver name.
- `y8_replay`: a folder of 8-bit PGM files.

For a colour camera ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)):

- `pixel_format` is `YCbCr420_8_YY_CbCr_Semiplanar`. This value chooses the path through the ISP.
- `csi_video` is the node of the ISP main path. The bridge finds the parameter node of the same ISP.
- `white_balance_red` and `white_balance_blue` are the two gains. The defaults are constants of the sensor.

The other new keys of a camera entry are `encoder` (`mpp` or `x264`), `gop`, `qp_min`,
`qp_max`, `max_bitrate_mbps`, `csi_clock` and `dma_heap`. The default of `pixel_format` is
`Mono8` for these sources. CSI cameras map to stream channels by CSI port, through the video node
of each port.

## 8. Modes and the encoder budget

- Modes: the full sensor size, plus centred 1920x1080 and 1280x720 crops where the sensor
  allows them (step 3). The frame rates go from 30 fps up to the limit of the sensor.
- The IMX219 has only the 1920x1080 crop at first. Its mode 1640x1232 shows the full view, but it needs a longer
  line in the driver ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).
- The budget of the encoder of the RV1126B is 250 Mpx/s for all H.264 streams together, at each size
  ([ADR-VYB4](../decisions/entries/VYB4-the-encoder-budget-of-the-aura.md)). The datasheet gives 4K30,
  about 249 Mpx/s. The measured limit for 4:2:0 all-intra is a little higher.
- The bridge refuses a frame rate, a video mode or a start that would take the streams over the budget.
  It counts each H.264 source that acquires. A frame rate or a video mode gets `INVALID_PARAMETER`, and a
  start gets `ACCESS_DENIED`. The value stays as it was, and the log gives the reason. A CSI camera does not offer a rate that is over the budget
  by itself.

## 9. Tests and the timing rig

Tests on any system:

- The Y8 replay source and the x264 test encoder run the whole encode path on the laptop and in
  CI. The loopback test decodes the access units with `ffmpeg` and checks the luma and the flat
  chroma.
- Step 1 compares the x264 and MPP output on the same replay frames.

The timing rig measures the per-model offset and the jitter of each camera with the least
hardware:

- One LED gives a pulse of about 1 µs at a period a little off the frame period, so the pulse
  moves across the exposure window. Over a few thousand frames, the brightness of the LED against
  (pulse time − frame stamp) gives a trapezoid. Its edges give the start and the end of exposure
  against the stamp, and their width gives the jitter of the stamp. The expected accuracy of the
  mean offset is 0.1 to 0.5 µs (estimate, not measured).
- The PWM block of the Aura drives the LED. The bridge locks the PWM to CLOCK\_MONOTONIC with clock
  reads before and after its enable write, closed by a read of the pin. If Linux cannot reach the
  PWM, the fallback is mmap'd GPIO register writes with a read of the pin, on an isolated core at
  SCHED\_FIFO.
- The parts: one red AlInGaP LED, one logic-level MOSFET and one resistor. A loopback wire takes
  the LED drive to a GPIO input.
- Each CSI camera with a strobe output sends it to a GPIO input. The kernel stamps each edge. This
  checks each frame. The rig checks the strobe of each model against the LED once. The AR0234M
  strobe is J2 pin 3 on the camera. The GMAX4002M strobe is on the I/O header of the ADP-MV1-V2.
  The OV9281 strobe is used only if the board brings it out.
- USB cameras are measured on the Aura with the same rig. Their offsets are used again on Windows
  and the laptop. No microcontroller is needed.
- In Phase 3 the same PWM drives the camera trigger and the LED.

## 10. Receiver requirements

SkellyCam plans this work. Section 10 of the [Phase 1 spec](phase1-bridge.md#10-receiver-requirements-for-skellycam)
lists the requirements for H.264:

- Accept the GVSP H.264 payload type with extended chunks. The viva-genicam fork assembles H.264
  blocks as it assembles JPEG blocks.
- Take the timestamp of an H.264 frame from `ChunkTimestamp`.
- Decode the access unit as standard H.264, and use the luma plane of a `Mono8` source.
- For a different `PixelFormat`, the chroma is real. Take the range and the matrix from the SPS.

## 11. Build steps

Each step is one pull request on an `agent/` branch, in this order. Each step is tested on the
Aura before the next step starts.

| Step | Adds | Done when |
|---|---|---|
| 1 | OV9281 capture, the encoder interface with MPP and x264, the Y8 replay source, GVSP H.264 out, H.264 assembly in the viva-genicam fork | The receiver gets an OV9281 stream of 1280x720 or larger at 30 fps or more from the Aura, and the replay tests pass on the laptop |
| 2a | The encoder budget test | The budget in Mpx/s is measured for each mode, with one and two streams, and the budget check uses it |
| 2b | The timestamp offset test with the timing rig | The per-model offset and the frame-start jitter are measured for the OV9281 and one USB camera |
| 3 | The `mvcam` port with exposure and gain controls, and the AR0234M | The AR0234M streams at full size and with both crops |
| 4 | The GMAX4002M | The GMAX4002M streams through the ADP-MV1-V2 |
| 5 | Sensor detection at boot | A change of camera on an Aura that is off needs no change of config |
| 6 | The IMX219 through the ISP, in colour. This step does not wait for steps 2b to 5. | The user accepts the colours of a decoded picture, a bright area is white, and the OV9281 on the other port does not change |

Sensor detection (step 5): the device tree describes each sensor type on each CSI port, and each
driver probes for its own chip. The bridge reads the model and the lanes from the driver. If VICAP
does not start when a described sensor is missing, the fallback is a boot script that probes I2C,
picks the device tree overlay and reboots once, only when the camera type changed.

## 12. Facts to verify

- The kernel version of the Aura SDK, and the build of the v6.6 `ov9282` driver on it.
- VICAP: the BOOTTIME clock, the frame-start jitter, a DMA buffer larger than the `GREY` image,
  and a sensor driver with no private Rockchip ioctls.
- MPP: the command values and config keys of the headers, and IDR output with SPS and PPS for
  each frame at GOP 1. Also `prep:colorrange` and `prep:colorspace` in a stream of the Aura.
- The GVSP H.264 payload type, leader layout and packetization mode.
- The PWM of the Aura from Linux, and its clock source.
- `mvcam` support of the GMAX4002M on Rockchip.
- Strobe polarity and offset of each model.
- The IMX219 on the D-PHY of the Aura: the mode of its clock lane.
- Two sensor types on one CSI port, with one of them missing.

## Sources

- Rockchip MPP, develop branch, Dec 2026: `inc/rk_mpi.h`, `rk_mpi_cmd.h`, `rk_venc_cmd.h`,
  `rk_venc_rc.h`, `mpp_buffer.h`, `mpp_frame.h`, `mpp_packet.h`, `mpp/base/mpp_enc_cfg.cpp`.
- Rockchip kernel, `develop-6.1`, Dec 2026: `rv1126b.dtsi`, `rv1126b-evb-cam-csi0.dtsi`,
  `drivers/media/i2c/ov9282.c`, `drivers/media/i2c/ov9281.c`, the `rv1126b_ipc_defconfig`.
- Linux v6.6: `drivers/media/i2c/ov9282.c`, the V4L2 and DMA heap UAPI headers.
- Wireshark GVSP dissector source, Dec 2026: `dissect_h264_leader`.
- VEYE wiki pages and BSP repositories (`rk35xx_veye_bsp`, `rk35xx_firefly`, `mvcam_raspberrypi`).
- Rockchip RV1126B datasheet, and the LuckFox Aura product page.
