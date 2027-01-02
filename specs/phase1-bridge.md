# USB to GigE Vision camera bridge: Phase 1 spec

2026-12-10, Dom Scott

This spec is a normative document of this repository ([`AGENTS.md`](../AGENTS.md#4-project-rules)). A change to it needs a decision entry. The entries that record the Phase 1 decisions, with their reasons and the alternatives rejected, are in the [decision log](../decisions/README.md).

Status: agreed with Dom over two rounds of questions on Dec 10, 2026. This is the Phase 1 spec for the bridge itself, plus the receiver requirements SkellyCam needs to plan its side. Items marked "verify" come from public sources (Aravis and Wireshark source code, kernel docs) rather than the paywalled GigE Vision spec, and should be checked during implementation.

## 1. Goal and scope

A Linux application that takes 1 to 4 USB UVC cameras delivering MJPEG and presents them on one Ethernet interface as a single GigE Vision device. MJPEG frames pass through untouched. The aims are the highest frame rate the cameras allow, packet pacing that never swamps the network or the receiver, and the most accurate relative timestamps for when light hits the sensor, expressed against the receiving PC's clock.

In scope for Phase 1:

- USB UVC cameras, MJPEG only.
- One GigE Vision device, one stream channel per camera.
- Start-of-exposure timestamps recovered from each camera's own clock, synced to the host by timestamp latch ping-pong.
- Matching receiver support in SkellyCam (planned by SkellyCam from section 10).

Out of scope for Phase 1:

- GigE Vision certification or formal compliance testing.
- Multicast streaming.
- IP configuration over GVCP (persistent IP, DHCP, LLA control). The OS sets the IP; the bootstrap registers report it.
- Any decoding, transcoding or re-encoding of frames.
- CSI cameras and H.264 (Phase 2, [`phase2-csi.md`](phase2-csi.md); [ADR-6C6V](../decisions/entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md)).
- Hardware triggers, strobe and action commands (Phase 3).

## 2. Cameras and hardware targets

Cameras:

- ELP AR0234 and DECXIN AR0234 boards: USB 3.0, advertised 1080p120 MJPEG.
- DECXIN OV9281 boards: USB 2.0. A USB 2.0 isochronous camera tops out near 24.6 MB/s, about 200 KB per frame at 120 fps, and two of them on one USB 2.0 bus will not both get full-rate bandwidth.

Targets, in order ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)):

1. Windows 10 22H2 and Windows 11, on x86\_64. This is the first development and test platform.
2. A Linux laptop (x86).
3. LuckFox Aura (Rockchip RV1126B). Facts that matter:
   - Gigabit Ethernet on the SoC's own GMAC, which supports IEEE 1588 packet timestamping and TCP/UDP segmentation offload.
   - One USB 3.0 port (Type-C, OTG). Four USB 2.0 Type-A ports sit behind one hub on a single USB 2.0 host, so only about one OV9281 can run at full rate there.
   - Running more than one AR0234 at full rate needs a powered USB 3.0 hub on the Type-C port, used in host mode.
4. The Rockchip RK3588 successor expected in Q1 2027.

Phase 1 contains nothing Rockchip-specific. The same code runs on the laptop and the Aura. The whole bridge (capture, GVCP, GVSP and the timestamp latch) also runs on Windows.

Performance targets:

| Level | Target |
| --- | --- |
| Must have | 2× 720p120 on separate USB root ports, with zero frames dropped by the bridge over a 10-minute run |
| Must have where the camera can deliver it | 1× 1080p120 (AR0234 on USB 3.0) |
| Best effort, higher is better | 3 to 4 cameras, and 2× 1080p120 within the link budget |
| Measured, not pass/fail | Bridge latency, from frame arrival to last packet sent |

## 3. Architecture

- Language: Rust.
- Base: a fork of the viva-genicam project's simulated GigE device code (MIT) [@viva-genicam]. It already handles discovery, register and memory access, packet resend, events, chunk data, action commands and GevSCPD pacing, with a selectable payload type. It is a young, single-maintainer project, so we fork it and own our copy.
- Capture: one module for each platform, behind one interface ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)):
  - A backend lists the cameras and opens one camera. A camera starts, stops, applies controls and gives the next frame.
  - Linux: V4L2 via a Rust V4L2 crate, MJPEG buffers via mmap, plus the UVC metadata node for each camera (section 6).
  - Windows: Media Foundation, as in the `dom/native-jpeg` branch of SkellyCam. The asynchronous source reader gives the native MJPEG type with no converters. Exposure uses IAMCameraControl in log2 seconds and gain uses IAMVideoProcAmp, with IKsControl as the fallback.
  - Replay: a folder of JPEG files, on each platform, for tests.
  - Each module builds only on its own platform. UVC clock recovery is shared. A Mac module can come later behind the same interface.
  - On Windows, each Media Foundation call that can block runs on its own thread with a limit of 5 s. A camera that does not answer in time is lost and opens again (section 9).
- Licence: MIT. The repo is new, under Dom's GitHub account, and may move to the FreeMoCap organisation later.
- One process with a capture thread per camera, on each platform, a timing task per camera, a GVCP control server, and one GVSP sender per stream channel.

## 4. GigE Vision device model

- One device on one IP address, answering GVCP on UDP port 3956 ([ADR-12FC](../decisions/entries/12FC-gvcp-port-3956.md)).
- N stream channels, one per camera (N = 1 to 4), each streaming to its own destination port. GevStreamChannelCount reports N.
- Per-camera GenICam features sit under the SFNC SourceSelector (Source0 to Source3). Source i is fixed to stream channel i.
- A receiver selects each stream channel through GevStreamChannelSelector and opens one stream per channel.
- The GenICam XML is generated at bridge start-up from the configured and detected cameras, and served from device memory via the bootstrap XML URL (local:...).

## 5. Protocol features

### GVCP (control channel)

Must have:

- DISCOVERY (0x0002) and its broadcast reply.
- READREG (0x0080) and WRITEREG (0x0082).
- READMEM (0x0084), used for the XML, and WRITEMEM (0x0086).
- Control channel privilege (CCP register 0x0A00), with exclusive control and heartbeat timeout (0x0938). Control is released when heartbeats stop.
- PACKETRESEND (0x0040), including the extended-ID form. The bridge keeps each stream's recent frames for resend until a frame is a set number of frames old.
- Extended IDs: 64-bit block IDs and 32-bit packet IDs (GEV 2.0).
- The GevSCPS fire-test-packet and do-not-fragment bits on each stream channel, so the receiver's automatic packet size test works.
- Correct capability bits in register 0x0934 for everything above.

Nice to have:

- FORCEIP (0x0004).
- Event channel (EVENT / EVENTDATA), used for lost-camera and frame-drop events.

Later (Phase 3, [ADR-6C6V](../decisions/entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md)), with room kept now:

- ACTION (0x0100) and scheduled actions. Keep the action device key (0x090C) and the group key and mask registers (0x9800 + 0x10·i) free in the register map.

Not needed: command concatenation, PENDING\_ACK, multiple message channels, multicast.

### GVSP (stream channels)

- Payload type JPEG (0x0006), extended chunk mode on, so payload type 0x4006 (verify).
- The leader carries a 64-bit timestamp (start of exposure, section 6), payload data size, timestamp tick frequency and data format.
- Data packets carry the JPEG bytes, then the chunk data. The trailer is generic.
- The block ID is the camera's capture sequence number, so any drop shows up as a gap at the receiver.
- Packet size: default 1500-byte MTU, configurable up to 9000 (GevSCPSPacketSize). The receiver settles the working size with the test packet.
- UDP segmentation offload (UDP\_SEGMENT) is used where the NIC supports it, to cut sender CPU at high packet rates.

Register addresses are from the Wireshark GVCP dissector and Aravis. Verify them against the GigE Vision spec.

## 6. Timing

### What the timestamp means

- The GVSP leader timestamp and ChunkTimestamp mark the start of exposure of that frame.
- ChunkExposureTime carries the exposure. The receiver computes mid-exposure as start + exposure / 2.
- The device clock is the bridge's CLOCK\_MONOTONIC on Linux and QueryPerformanceCounter on Windows, in nanoseconds. GevTimestampTickFrequency is 1,000,000,000.

### Recovering start of exposure from UVC

The kernel's default V4L2 timestamp is host time when the first USB packet of a frame arrives. That is after exposure, readout, JPEG encoding and USB transfer, even though uvcvideo flags it as start of exposure. Instead:

1. Open each camera's UVC metadata node (V4L2\_META\_FMT\_UVC). Each block gives host monotonic time, the host USB frame number, and the raw payload header: PTS (device clock at start of raw frame capture) and SCR (device clock plus device USB frame number).
2. Fit device clock to host monotonic time over a rolling window, using SCR to USB frame number to host time pairs. This is the method uvcvideo uses with its hw\_timestamps option, done in userspace so we can handle per-device quirks. The bridge measures the device clock rate. It uses the camera's dwClockFrequency only to accept a fit with a large spread, because a camera can declare a wrong rate ([ADR-ND1X](../decisions/entries/ND1X-linux-camera-control-and-frame-times.md)).
3. Convert each frame's PTS to host monotonic time. That gives the start-of-exposure estimate. The PTS comes from the last block of the frame, because the first packets can have the PTS of the previous frame ([ADR-ND1X](../decisions/entries/ND1X-linux-camera-control-and-frame-times.md)). When a recovered time is earlier than the last fallback time, the timestamps hold for up to 200 ms, until the recovered time passes them.
4. Fallback: if PTS or SCR are missing, zero, or fail sanity checks (non-monotonic, implausible rate), use first-packet host time minus a per-model latency.
5. Apply a fixed per-camera-model offset measured once with the LED test tool. This corrects for cameras whose PTS marks something other than true start of exposure.
6. Mark every frame with how its timestamp was made (section 7).

On Windows ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)):

- The first value is the sample time of Media Foundation, on the QPC clock, minus the per-model latency. Its frames have source 1 (fallback). A sample time that is later than the arrival time, or more than 200 ms earlier, is not used again until the camera opens again. The arrival time is used then.
- When the capture metadata holds the UVC payload header (MF\_CAPTURE\_METADATA\_FRAME\_RAWSTREAM, verify), the bridge recovers the device clock from PTS and SCR as above. Windows gives no host USB frame number, so the fit uses the envelope of SCR against the sample time. These frames have source 0 (recovered) and get the per-model offset.
- The metadata buffer needs a registry value for each camera. The user sets it; the test plan gives the steps.

Exposure control:

- Manual exposure is the default (ExposureAuto Off), so exposure time is known per frame.
- ExposureTime in microseconds maps to V4L2 exposure\_time\_absolute, which has 100 µs steps. ChunkExposureTime and ChunkGain report the values that the bridge sent to the camera.
- On Linux ([ADR-ND1X](../decisions/entries/ND1X-linux-camera-control-and-frame-times.md)):
  - The bridge sets auto or manual exposure before the stream starts. It sets the exposure and the gain after the first frame, because some cameras ignore an exposure that is set earlier. It then discards that frame and the next 4 frames.
  - The bridge sets exposure\_dynamic\_framerate to 0. It sets backlight\_compensation to 0 in manual exposure, and to the default of the camera in auto exposure.
  - The capture queue has 8 buffers.
- On Windows, exposure is a power of 2 in seconds. ExposureTime moves to the nearest step of the camera, and the feature and ChunkExposureTime report the value in use.
- Auto exposure stays available for a USB camera, but its frames report the last commanded value and flag it. A CSI camera and a Y8 replay have none: the bridge refuses ExposureAuto Continuous for such a source, and ignores `exposure_auto` in the config with a warning ([ADR-3Z78](../decisions/entries/3Z78-a-csi-camera-refuses-automatic-exposure.md)).

### LED test tool (in Phase 1)

A small tool that flashes an LED at known times while cameras film it, then compares each frame's recovered start of exposure with the true flash time. It reports the per-model offset and the jitter. The rig is one LED on a PWM of the Aura, with no microcontroller ([`phase2-csi.md`](phase2-csi.md#9-tests-and-the-timing-rig), [ADR-27A5](../decisions/entries/27A5-one-led-timing-rig.md)). USB cameras are measured on the Aura, and their offsets are used again on Windows and the laptop.

### Syncing the host to the bridge clock

The receiver (SkellyCam) uses the standard GigE Vision timestamp latch. The PC needs no PTP and no extra daemon.

1. The host records local time t0 and writes the latch bit (timestamp control 0x0944, latch bit 0x2; feature TimestampLatch / GevTimestampControlLatch). The ack arrives at t1.
2. The host reads the latched value (0x0948 / 0x094C; TimestampLatchValue / GevTimestampValue).
3. It pairs the device value with the midpoint of t0 and t1, keeps the lowest round-trip samples in each window, and fits offset and drift by linear regression. It repeats every few seconds.
4. To cut bridge-side jitter, the bridge latches using the kernel receive timestamp of the WRITEREG packet (SO\_TIMESTAMPNS), not the time userspace handles it. On Windows the bridge takes the receive time in userspace ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)).

Expected accuracy is tens of microseconds with software timestamps (estimate), well inside the UVC timing error.

### PTP

PTP (IEEE 1588) is an option next to the latch ([ADR-ZQB8](../decisions/entries/ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md), [ADR-H7JV](../decisions/entries/H7JV-the-bridge-runs-ptp4l-and-smooths-its-clock.md)). It gives two or more bridges one time.

- PTP is off by default. The feature PtpEnable or the config key `ptp` turns it on. The bridge refuses a change of PtpEnable while a source acquires, and it refuses TimestampReset while PTP is on.
- Only a device with a PTP hardware clock on its interface has the PTP features.
- The bridge runs `ptp4l` of linuxptp with the default profile while PTP is on. When `ptp4l` stops by itself, the bridge starts it again after 5 s. The PTP election chooses the master, and a bridge can be the master.
- The device clock is a line over CLOCK\_MONOTONIC. The bridge moves it to the PTP clock each second:
  - With no active stream, it steps to the PTP time.
  - With an active stream, a difference of 1 ms or less goes away gradually, with a rate of 100 ppm or less. A larger difference waits until no stream is active.
- When the master is lost, the streams continue with no jump, and PtpStatus and PtpGrandmasterClockID show the change.
- PtpServoStatus is Locked when the port is the master or follows one, and the device clock is not more than 5 µs from the PTP clock.
- The goal between two bridges is 1 µs. It is not measured yet.

## 7. GenICam features (XML)

Must have:

- Device control: DeviceVendorName, DeviceModelName, DeviceVersion, DeviceSerialNumber, DeviceUserID, DeviceFirmwareVersion.
- Source selection: SourceSelector (Source0 to Source3), SourceCount.
- Per source:
  - Width, Height and AcquisitionFrameRate. These are writable but accept only combinations the camera advertises; others are rejected.
  - ImageCompressionMode, fixed at JPEG.
  - PixelFormat, read-only, the decoded colour format (for example YCbCr422\_8, or Mono8 where the camera sends greyscale JPEG; verify per camera).
  - PayloadSize, set to a worst-case JPEG buffer size.
  - ExposureAuto (Off by default), ExposureTime, Gain.
  - AcquisitionMode (Continuous only), AcquisitionStart, AcquisitionStop.
- Transport: GevStreamChannelSelector, GevSCPSPacketSize (with the fire-test-packet and do-not-fragment bits), GevSCPD, GevSCPHostPort, GevSCDA, GevHeartbeatTimeout.
- Time: GevTimestampTickFrequency, TimestampLatch, TimestampLatchValue, TimestampReset. Also publish the older Gev names where they differ, for wider receiver compatibility.
- PTP, only on a device with a PTP clock (section 6): PtpEnable, PtpDataSetLatch, PtpStatus, PtpServoStatus, PtpOffsetFromMaster, PtpClockID and PtpGrandmasterClockID. A receiver writes PtpDataSetLatch before it reads the values.
- Throughput: DeviceLinkThroughputLimit and DeviceLinkThroughputLimitMode. BridgeThroughputSplitByNeed (custom, read-only) is 1: the bridge splits the limit by need (section 8). A bridge without this feature gives each stream an equal part.
- Chunks:
  - ChunkModeActive, ChunkSelector, ChunkEnable, ChunkTimestamp, ChunkExposureTime, ChunkGain.
  - A custom ChunkBridgeTimestampSource: 0 = recovered from the camera clock, 1 = first-packet fallback, 2 = auto exposure (last commanded value), 3 = CSI frame start ([ADR-4CFV](../decisions/entries/4CFV-csi-timestamps-from-frame-start.md)).
- BridgeConfigProblems (custom, read-only): a text with what the bridge could not use in its config file, one problem after the other with ` | ` between them. It is empty when there is no problem ([ADR-8F7C](../decisions/entries/8F7C-a-config-problem-stops-only-its-own-camera.md)).
- Sensors of the board, read-only, only on a Linux device that has them. The bridge reads them from sysfs, with no library of the maker ([ADR-R3P5](../decisions/entries/R3P5-the-bridge-shows-the-sensors-of-the-board.md)). A receiver can ignore them.
  - DeviceTemperature: the temperature of the main chip, in degrees Celsius.
  - BridgeAnalogInputSelector and BridgeAnalogInputVoltage (custom): the voltage at the selected analogue input.
- Bridge statistics (custom, read-only, per source): measured bitrate, frames captured, frames sent, frames dropped at the bridge, and timestamp fallbacks.

Nice to have:

- Other UVC controls (brightness, contrast, gamma, white balance) mapped to their SFNC names.
- JPEG quality (ImageCompressionQuality), where the camera exposes it through a UVC control or extension unit.
- A debug chunk carrying the raw UVC PTS and SCR. Off by default.

## 8. Network and pacing

- Each stream channel paces its packets so one frame spreads across about 70% of the frame interval, not one burst.
  - Primary mechanism: a token bucket gives each packet, or each group of packets, a send time. The bridge gives it to the kernel with that time (SO\_TXTIME, CLOCK\_MONOTONIC), and the fq qdisc on the egress interface sends it at that time ([ADR-CSJ1](../decisions/entries/CSJ1-a-send-time-for-each-packet-with-fq.md)).
  - On Linux, the data packets of a frame go to the kernel in groups, with one call for each group (UDP\_SEGMENT) ([ADR-0NDG](../decisions/entries/0NDG-short-groups-of-packets-go-out-in-one-call.md)). A group has at most 12000 bytes, which is 8 packets of 1500 bytes, and at most what the throughput limit sends in 0.1 ms, but always one packet ([ADR-F37E](../decisions/entries/F37E-the-bridge-fills-a-link-and-keeps-its-bursts-in-its-part.md)). So the bursts of many devices that share the port of one receiver stay short. A group has one send time: the time of its first packet. The mean rate of the stream and the packets on the wire stay the same.
  - The leader and the trailer go alone. With a gap of GevSCPD, each packet goes alone. When the kernel refuses a group, the bridge gives a warning, and each packet of that stream goes alone from then on. On Windows and macOS, each packet goes alone.
  - The bridge does not set SO\_MAX\_PACING\_RATE. For a UDP socket, Linux only lowers that rate and never raises it again.
  - After each frame, the bridge waits for the send time of the last packet, so late frames stay in the queue of the bridge and not in the kernel. It takes the next frame and prepares its packets in the last 2 ms of that wait, so the link is not idle during the preparation ([ADR-F37E](../decisions/entries/F37E-the-bridge-fills-a-link-and-keeps-its-bursts-in-its-part.md)).
  - Without fq, or when SO\_TXTIME fails, the bridge gives a warning and paces in userspace with the same token bucket.
  - The bridge checks for fq at start-up and warns if it is missing. Setting fq needs root, which belongs in the deployment notes.
  - Pacing rate = the frame size ÷ (0.7 × frame interval), capped by the stream's part of the throughput limit. The frame size is the larger of two sizes: a high percentile of the recent frame sizes, and the size of the frame that the stream sends now ([ADR-KEH1](../decisions/entries/KEH1-a-large-frame-sets-its-own-send-rate.md)).
- On Windows, pacing is in userspace only, because Windows has no equal of SO\_TXTIME with fq ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)). The user adds a firewall rule for UDP 3956.
- GevSCPD is honoured as an extra inter-packet gap on top of the pacing rate. The gap is part of the send time.
- DeviceLinkThroughputLimit defaults to 950 Mbit/s ([ADR-F37E](../decisions/entries/F37E-the-bridge-fills-a-link-and-keeps-its-bursts-in-its-part.md)). The bridge splits it between the active streams by the rate that each one needs ([ADR-DQG1](../decisions/entries/DQG1-the-streams-share-the-throughput-limit-by-need.md)). The need of a stream is its pacing rate without a limit.
  - When the sum of the needs is not above the limit, each stream gets its need.
  - When the needs do not fit, but each frame fits in its frame interval (0.7 × the sum of the needs), each part goes down by the same factor. The frames then spread over more than 70% of the interval, and none is lost.
  - When the frames do not fit, the largest streams get less than they need. The other streams get what one frame interval needs.
  - The sum of the send rates of all streams is never above the limit. A stream takes its rate for each frame, and only from what the other streams do not use at that moment. It waits when that is less than half of its part. A lower limit applies from the next frame of each stream.
  - A stream that starts has no need until its first frame. The bridge knows the size of that frame before it sends it.
  - A channel whose camera is absent or off takes no part.
  - The short bursts of the token bucket (100 µs) and the resent packets are not in the sum.
  - Each stream's measured bitrate is readable, so headroom is visible.
- Jumbo frames: default packets are 1500 bytes; up to 9000 are allowed once the receiver's test packet passes. The gain is mostly CPU: at 400 Mbit/s, 1500-byte packets are about 34,000 per second against about 5,600 at 9000. Every hop must support the size, and a mismatch silently drops large packets, which is why the test packet is a must-have.
- The bridge uses SO\_TXTIME with fq only, in software. ETF and hardware offload of the send times are not available on Rockchip's stmmac glue, so they are not used.

## 9. Frame handling, config and hot-plug

Drops:

- The bridge never sends a partial frame.
- Each stream has a 2-frame send queue. When full, the oldest frame is dropped and counted.
- Block IDs follow capture order, so every drop is a visible gap.

Capture warnings ([ADR-2P2H](../decisions/entries/2P2H-warnings-for-a-slow-usb-link-and-skipped-frames.md)):

- The bridge counts the frames that are lost between the camera and the bridge, from the gaps in the capture sequence. A frame that the driver marks as damaged is not sent, and is in this count. The frames before the first frame of a stream are not in it.
- The bridge logs a warning for these frames, at most once in 10 s for each camera. The statistics log has the count as `frames_skipped`. No GenICam feature has it.
- On Linux, the bridge logs a warning when it opens a USB 3 camera on a link of 480 Mbit/s or less. When the kernel does not show for certain that the camera is a USB 3 camera, the text says that it can be one.

Camera mapping and config:

- A camera entry with `usb = "any"` takes a USB camera on any port ([ADR-H7MK](../decisions/entries/H7MK-a-usb-camera-on-any-port.md)). The bridge gives it a camera that no other entry names. The bridge writes which camera had which channel in the file `usb_memory`, by default next to the config file, so a camera keeps its channel after a restart. A camera is the same one when its port and its serial number are the same, or on a new port when only one connected camera and only one channel have its serial number. A new camera gets a channel that no camera had, and only when there is none the channel of a camera that is not there.
- A camera entry can also name a USB port path. The serial number is used only where it is unique (cheap cameras often share serials).
- On Windows, an entry names a camera by its camera ID: the first 2 bytes of the SHA-256 of the lower-case symbolic link of the camera, as 4 hex digits, as in SkellyCam ([ADR-2XDX](../decisions/entries/2XDX-windows-target-and-capture-modules.md)). The link holds the USB port, so the ID stays the same on the same port. Virtual cameras are refused.
- A small config file holds:
  - the camera-to-channel mapping;
  - the network interface;
  - default video mode, exposure and gain per channel;
  - the device name strings;
  - `ptp`, which turns PTP on at the start (section 6).
- Everything else is set live over GenICam.

Problems in the config file ([ADR-8F7C](../decisions/entries/8F7C-a-config-problem-stops-only-its-own-camera.md)):

- A problem in the text of the config file does not stop the bridge. The bridge never uses a default config in place of the file.
- The bridge ignores a setting that it does not know.
- A camera entry with a bad value or a wrong combination of settings is off. Its channel stays, with the BridgeCameraStatus ConfigError (5), until a restart. The other cameras work. The same applies to a channel with no entry below the highest channel, and to a channel with two entries.
- A channel with `usb = "any"` does not take the camera that a different entry names, also when that entry is off for a bad value of a different setting.
- A bad value of a setting of the device is ignored, and the setting has its normal value.
- When the file is not TOML, all cameras are off. The bridge uses only the settings of the device above the first table.
- The log and the feature BridgeConfigProblems give each problem, with its channel and its setting.

Missing at the start ([ADR-8S6F](../decisions/entries/8S6F-a-missing-camera-keeps-its-channel.md)):

- The bridge starts when a camera of the config does not open, also when no camera opens. It logs a warning with the reason.
- The channel of the missing camera stays, with the BridgeCameraStatus Absent (0) and one mode, from the config. Each other camera keeps its channel number and works.
- The bridge looks for the missing camera each second. When the camera appears, the bridge starts again to use it, because the XML is built at start-up. It does this only when no application has control.
- For the entries with `usb = "any"`, the bridge looks for new USB cameras each second while no application has control. When the change lasts 3 s, it starts again.
- The bridge does not look for a missing CSI camera, because the kernel finds a CSI sensor only when the board starts.

Change of the network address ([ADR-2G5K](../decisions/entries/2G5K-the-bridge-follows-its-network-address.md)):

- The bridge compares the address, the mask and the gateway of its network interface with its registers each second.
- When they are different for 3 s and no application has control, the bridge starts again. Then the registers have the new address, and the bridge sends the streams from it.
- An interface with no address, for example with no cable, is not a change.

Hot-plug:

- If a camera disappears mid-stream, its channel stops and, with the event channel, sends a lost-camera event. Other channels keep running.
- While a camera does not stream, the bridge asks each second if it is still there. When it is gone, or when the bridge cannot open it, its BridgeCameraStatus is Absent ([ADR-RNW5](../decisions/entries/RNW5-find-an-unplugged-camera-that-does-not-stream.md)). The Linux and Windows modules for USB cameras can tell.
- When a camera reappears on the same port, it reopens on the same channel with its last settings.
- When a stream does not start, or gives no frame for 2 s and for 10 frame times, the bridge opens the camera again. It tries once each second ([ADR-ND1X](../decisions/entries/ND1X-linux-camera-control-and-frame-times.md)).
- On Windows, a camera that does not answer a Media Foundation call in 5 s is lost in the same way. The bridge leaves its objects alone and opens the camera again.
- A different camera model on that port is reported as an error until restart, because the XML's mode list is built at start-up.

## 10. Receiver requirements for SkellyCam

SkellyCam plans this work. These are the requirements its side must meet to use the bridge:

1. Discover the bridge, take control, and keep the heartbeat.
2. Read the XML, enumerate sources, and configure each one: mode, exposure, gain, chunks on.
3. Run the automatic packet size test per stream, then open one stream per source.
   - Before the packet size test of each stream channel, read the SCSP register (`GevSCSP`). When it is not 0, send one UDP packet from the stream socket to that port of the bridge. A stateful firewall on the receiver then lets the stream in ([ADR-RZB5](../decisions/entries/RZB5-the-receiver-opens-its-firewall-for-the-stream.md)).
   - While the stream socket is open, send the same packet again at least each 30 s, also when no frame comes. Windows Firewall closes the way after 60 s to 120 s with no packet. The `rx` and `record` commands do this each 20 s ([ADR-4ZE9](../decisions/entries/4ZE9-the-receiver-keeps-its-firewall-open.md)).
4. Accept GVSP JPEG payloads with extended chunks, including resend requests and extended IDs.
   - Route ([ADR-DVG3](../decisions/entries/DVG3-viva-genicam-receiver-and-no-aravis.md)): SkellyCam receives with viva-genicam (Rust, MIT, with Python wheels), from a fork under Dom's account until the author accepts the fixes.
   - The fork adds JPEG frame assembly with chunks, resend and extended IDs, keeps the leader timestamp, and adds a stream channel option to the Python API.
   - The bridge tests use the same viva-genicam code. The bridge does not use Aravis.
5. Parse ChunkTimestamp, ChunkExposureTime, ChunkGain and ChunkBridgeTimestampSource for every frame.
6. Run the timestamp latch sync in section 6 for the full recording, and convert each frame's mid-exposure time into the host clock.
   - When the bridge has PTP ([ADR-ZQB8](../decisions/entries/ZQB8-ptp-as-an-option-next-to-the-timestamp-latch.md)): read `PtpStatus`. The receiver can ignore PTP and still work.
   - Record the sync method, its estimated error, and the time of each loss of the PTP lock.
   - Do not turn PTP on or off while a stream is active.
7. Detect block ID gaps and report dropped frames per camera.
8. Decode JPEG with SkellyCam's existing decode path. The bridge never decodes.
9. Show per-camera stats: fps, bitrate, drops and the timestamp source mix.
10. For a CSI source (Phase 2, [ADR-7CBK](../decisions/entries/7CBK-flat-chroma-all-intra-h264-for-csi.md)): accept the GVSP H.264 payload type with extended chunks, take the timestamp of each frame from ChunkTimestamp (the H.264 leader has none), and decode each access unit as standard 4:2:0 H.264. A `Mono8` source has flat chroma, so the receiver uses the luma plane. For a different `PixelFormat`, the chroma is real. Take the range and the matrix from the SPS ([ADR-8WXC](../decisions/entries/8WXC-the-isp-with-fixed-parameters-for-a-colour-csi-camera.md)).

This receiver code should be generic enough to grow into support for other GigE Vision cameras later.

## 11. Development setup and acceptance tests

Setup:

- The bridge runs on Dom's Windows computer, then on his Linux laptop, with the cameras attached. SkellyCam runs on a second PC, over a direct cable or a switch.
- A loopback mode, with bridge and receiver on one machine, covers quick tests. The tests use the bridge's own test receiver and viva-genicam ([ADR-DVG3](../decisions/entries/DVG3-viva-genicam-receiver-and-no-aravis.md)).

Acceptance tests:

1. 2× 720p120 for 10 minutes, with zero frames dropped by the bridge and no gaps at the receiver on a clean link.
2. 1× 1080p120 for 10 minutes on an AR0234 over USB 3.0.
3. viva-genicam, from the same fork as SkellyCam, shows every stream, and Wireshark's GVSP dissector parses packets with no errors ([ADR-DVG3](../decisions/entries/DVG3-viva-genicam-receiver-and-no-aravis.md)).
4. LED test: per-model offset measured, and recovered start-of-exposure jitter reported per camera.
5. Sync: latch ping-pong offset and drift stable over 10 minutes, with residuals reported.
6. Pacing: no frame's packets go out faster than the configured rate, checked by capture on the receiving PC.
7. Hot-plug: unplugging one camera leaves the others running, and replugging restores its channel.
8. The same build runs on the LuckFox Aura with one AR0234 on USB 3.0.
9. On Windows, tests 1, 2, 3, 6 and 7 pass, and the frames report source 0 when the metadata buffer is on.

## 12. Measure early (risks)

- Real MJPEG frame sizes per camera and mode. These set the link budget. Two AR0234s at 1080p120 may approach the gigabit limit.
- Whether each camera sends usable PTS and SCR. Cheap bridge chips vary, and the fallback covers bad ones.
- Whether exposure\_time\_absolute is applied exactly, and readable under auto exposure.
- Jumbo frame support on the laptop NIC and the switch.
- The maturity of viva-genicam's device code under real load.
- USB topology on the Aura: one USB 3.0 port, and USB 2.0 ports behind one hub.

## 13. Hooks for later phases

- Phase 2 (CSI and H.264): the spec is [`phase2-csi.md`](phase2-csi.md) ([ADR-6C6V](../decisions/entries/6C6V-csi-cameras-on-rockchip-linux-as-phase-2.md)).
  - The H.264 payload type (0x0008) needs the same receiver fix, so the viva-genicam fork in section 10 covers H.264 too ([ADR-DVG3](../decisions/entries/DVG3-viva-genicam-receiver-and-no-aravis.md)).
- Phase 3 (triggers):
  - Action commands, scheduled actions and GPIO trigger output. Registers are reserved now.
  - The Aura's GMAC has IEEE 1588 timestamping, so PTP-scheduled triggers are possible later.

## Sources

- Aravis source, main branch, Dec 2026: GVSP receiver and buffer payload types.
- Wireshark GVSP and GVCP dissector source: payload types, opcodes, register offsets.
- Linux uvcvideo driver source and the V4L2 UVC metadata format docs.
- viva-genicam repository: Rust simulated GigE device, and the receiver crates (0.13.1).
- Rockchip RV1126B datasheet v1.1, and CNX Software's Luckfox Aura article (Dec 2025).
- The tc-fq and tc-etf man pages, and the chrony FAQ on hardware timestamping.
